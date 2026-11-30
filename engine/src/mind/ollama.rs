use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ukoo_core::Message;

use crate::mind::budget::Budget;

// Long enough that a pause in the conversation doesn't unload the model.
const KEEP_ALIVE: &str = "30m";
const CONNECT_WITHIN: Duration = Duration::from_secs(5);
// Per read, not per reply, and generous: a model loaded cold on a swapping Mac can take a minute to say anything.
const SILENT_FOR_AT_MOST: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    /// In tests, a Mind whose replies are written beforehand.
    #[cfg(test)]
    script: Option<std::sync::Arc<std::sync::Mutex<Script>>>,
    /// In live evals, what keeps them from filling the Mac (`guard`).
    #[cfg(test)]
    guard: Option<std::sync::Arc<super::guard::Guard>>,
}

/// A Mind for tests: it writes the replies given, in order, and keeps every request it was sent.
#[cfg(test)]
#[derive(Default)]
pub struct Script {
    pub replies: std::collections::VecDeque<String>,
    /// Each request's messages, as (role, content); an unload is kept among them as ("unload", the Mind's name).
    pub sent: Vec<Vec<(&'static str, String)>>,
}

pub struct ChatOpts {
    pub num_ctx: u32,
    pub num_predict: i32,
    pub think: Option<bool>,
    pub format: Option<Value>,
    pub temperature: f32,
    pub repeat_penalty: Option<f32>,
    /// How long the model stays loaded after this, when not the usual.
    pub keep_alive: Option<&'static str>,
}

pub struct Generated {
    pub text: String,
    pub prompt_tokens: Option<u64>,
    pub prefill: Option<Duration>,
    pub total: Duration,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [Message],
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'a Value>,
    keep_alive: &'a str,
    options: RequestOptions,
}

#[derive(Serialize)]
struct RequestOptions {
    num_ctx: u32,
    num_predict: i32,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    repeat_penalty: Option<f32>,
}

#[derive(Deserialize)]
struct ChatChunk {
    message: Option<ChunkMessage>,
    #[serde(default)]
    done: bool,
    error: Option<String>,
    prompt_eval_count: Option<u64>,
    prompt_eval_duration: Option<u64>,
}

#[derive(Deserialize)]
struct ChunkMessage {
    #[serde(default)]
    content: String,
}

/// The Minds Ollama lists as loaded (`/api/ps`) or installed (`/api/tags`).
#[derive(Deserialize)]
struct Models {
    models: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    name: String,
    size: u64,
}

/// Whether two names are the same Mind: Ollama adds ":latest" to a name without a tag.
pub fn same(a: &str, b: &str) -> bool {
    tagged(a) == tagged(b)
}

pub fn tagged(name: &str) -> String {
    if name.contains(':') { name.to_string() } else { format!("{name}:latest") }
}

impl Client {
    pub fn new(base: &str) -> Result<Self> {
        Ok(Self {
            // A proxy configured for the office network must not intercept localhost calls.
            http: reqwest::Client::builder().no_proxy().connect_timeout(CONNECT_WITHIN).read_timeout(SILENT_FOR_AT_MOST).build()?,
            base: base.trim_end_matches('/').to_string(),
            #[cfg(test)]
            script: None,
            #[cfg(test)]
            guard: None,
        })
    }

    /// The client a live eval uses: this Mac's Ollama, through a guard that waits its turn and pauses when memory runs
    /// low (`guard`).
    #[cfg(test)]
    pub fn for_evals() -> Client {
        let mut client = Client::new("http://localhost:11434").unwrap();
        client.guard = Some(std::sync::Arc::default());
        client
    }

    /// The Minds Ollama has loaded, with their sizes in bytes.
    pub async fn loaded(&self) -> Result<Vec<(String, u64)>> {
        let running: Models = self.http.get(self.url("/api/ps")).send().await?.json().await?;
        Ok(running.models.into_iter().map(|model| (model.name, model.size)).collect())
    }

    /// How big `model` is on disk, in bytes; none if it isn't installed.
    #[cfg(test)]
    pub async fn on_disk(&self, model: &str) -> Result<Option<u64>> {
        let installed: Models = self.http.get(self.url("/api/tags")).send().await?.json().await?;
        Ok(installed.models.into_iter().find(|m| same(&m.name, model)).map(|m| m.size))
    }

    /// Has Ollama drop `model` from memory now.
    pub async fn unload(&self, model: &str) -> Result<()> {
        #[cfg(test)]
        if let Some(script) = &self.script {
            script.lock().unwrap().sent.push(vec![("unload", model.to_string())]);
            return Ok(());
        }
        let resp = self.http.post(self.url("/api/generate")).json(&json!({ "model": model, "keep_alive": 0 })).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            bail!("Ollama returned {status}: {}", resp.text().await.unwrap_or_default());
        }
        Ok(())
    }

    /// A client that never reaches Ollama: chat writes `replies` in order, and embeddings are all one vector.
    #[cfg(test)]
    pub fn scripted(replies: &[&str]) -> (Client, std::sync::Arc<std::sync::Mutex<Script>>) {
        let script = std::sync::Arc::new(std::sync::Mutex::new(Script {
            replies: replies.iter().map(ToString::to_string).collect(),
            sent: Vec::new(),
        }));
        let mut client = Client::new("http://127.0.0.1:9").unwrap();
        client.script = Some(script.clone());
        (client, script)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Ollama's version, which also says it's running.
    pub async fn version(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct Version {
            version: String,
        }
        let resp = self.http.get(self.url("/api/version")).send().await.with_context(|| format!("no Ollama at {}", self.base))?;
        Ok(resp.error_for_status()?.json::<Version>().await?.version)
    }

    /// The models installed, each with its digest: the fingerprint of its manifest, which names its files.
    pub async fn installed(&self) -> Result<Vec<(String, String)>> {
        #[derive(Deserialize)]
        struct Installed {
            models: Vec<Model>,
        }
        #[derive(Deserialize)]
        struct Model {
            name: String,
            digest: String,
        }
        let installed: Installed = self.http.get(self.url("/api/tags")).send().await?.error_for_status()?.json().await?;
        Ok(installed.models.into_iter().map(|model| (model.name, model.digest)).collect())
    }

    /// Downloads `model` from ollama.com, telling `progress` what it's doing and the bytes done of each file. Ollama checks
    /// each file and carries on a stopped pull where it stopped.
    pub async fn pull(&self, model: &str, mut progress: impl FnMut(&str, u64, u64)) -> Result<()> {
        #[derive(Deserialize)]
        struct Step {
            #[serde(default)]
            status: String,
            #[serde(default)]
            total: u64,
            #[serde(default)]
            completed: u64,
            error: Option<String>,
        }
        let mut resp = self.http.post(self.url("/api/pull")).json(&json!({ "model": model })).send().await?.error_for_status()?;
        let mut pending = Vec::new();
        let mut last = String::new();
        while let Some(bytes) = resp.chunk().await? {
            pending.extend_from_slice(&bytes);
            while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let step: Step = serde_json::from_slice(&line).context("unexpected line from Ollama")?;
                if let Some(error) = step.error {
                    bail!("Ollama couldn't pull {model}: {error}");
                }
                progress(&step.status, step.completed, step.total);
                last = step.status;
            }
        }
        if last != "success" {
            bail!("the pull of {model} stopped before it finished");
        }
        Ok(())
    }

    /// Gives the installed `from` a second name, `to`, as `ollama cp` does: the same files, so no more disk.
    pub async fn copy(&self, from: &str, to: &str) -> Result<()> {
        let resp = self.http.post(self.url("/api/copy")).json(&json!({ "source": from, "destination": to })).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            bail!("Ollama couldn't name {from} {to}: {status} {}", resp.text().await.unwrap_or_default());
        }
        Ok(())
    }

    /// Deletes `model`, as `ollama rm` does: the files another name still uses stay.
    pub async fn delete(&self, model: &str) -> Result<()> {
        let resp = self.http.delete(self.url("/api/delete")).json(&json!({ "model": model })).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            bail!("Ollama couldn't delete {model}: {status} {}", resp.text().await.unwrap_or_default());
        }
        Ok(())
    }

    /// What the model can do, such as "thinking"; fails with a hint when it isn't installed.
    pub async fn capabilities(&self, model: &str) -> Result<Vec<String>> {
        #[cfg(test)]
        if self.script.is_some() {
            return Ok(Vec::new());
        }
        #[derive(Deserialize)]
        struct Show {
            #[serde(default)]
            capabilities: Vec<String>,
        }
        let resp = self
            .http
            .post(self.url("/api/show"))
            .json(&json!({ "model": model }))
            .send()
            .await
            .with_context(|| format!("can't reach Ollama at {}; is it running?", self.base))?;
        if !resp.status().is_success() {
            bail!("{model} isn't installed; try `ollama pull {model}`");
        }
        Ok(resp.json::<Show>().await?.capabilities)
    }

    /// Embeds `inputs` in one request; vectors come back in input order.
    pub async fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        #[cfg(test)]
        if self.script.is_some() {
            return Ok(inputs.iter().map(|_| vec![1.0, 0.0]).collect());
        }
        #[cfg(test)]
        if let Some(guard) = &self.guard {
            guard.before(self, model).await;
        }
        #[derive(Deserialize)]
        struct Embedded {
            embeddings: Vec<Vec<f32>>,
        }
        let resp = self
            .http
            .post(self.url("/api/embed"))
            .json(&json!({ "model": model, "input": inputs, "keep_alive": Budget::here().embedder_keep_alive(KEEP_ALIVE) }))
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            bail!("Ollama returned {status} for {model}: {}", resp.text().await.unwrap_or_default());
        }
        Ok(resp.json::<Embedded>().await?.embeddings)
    }

    /// Streams the reply, handing each piece to `on_text` as it arrives.
    pub async fn chat(&self, model: &str, messages: &[Message], opts: &ChatOpts, mut on_text: impl FnMut(&str)) -> Result<Generated> {
        #[cfg(test)]
        if let Some(script) = &self.script {
            let mut script = script.lock().unwrap();
            script.sent.push(messages.iter().map(|m| (m.role, m.content.clone())).collect());
            // A warm-up or a read-ahead asks for a token, and gets nothing.
            let text = if opts.num_predict <= 1 { String::new() } else { script.replies.pop_front().unwrap_or_default() };
            if !text.is_empty() {
                on_text(&text);
            }
            return Ok(Generated { text, prompt_tokens: None, prefill: None, total: Duration::ZERO });
        }
        #[cfg(test)]
        if let Some(guard) = &self.guard {
            guard.before(self, model).await;
        }
        let request = ChatRequest {
            model,
            messages,
            stream: true,
            think: opts.think,
            format: opts.format.as_ref(),
            keep_alive: opts.keep_alive.unwrap_or(KEEP_ALIVE),
            options: RequestOptions {
                num_ctx: opts.num_ctx,
                num_predict: opts.num_predict,
                temperature: opts.temperature,
                repeat_penalty: opts.repeat_penalty,
            },
        };

        let start = Instant::now();
        let mut resp = self.http.post(self.url("/api/chat")).json(&request).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            bail!("Ollama returned {status}: {}", resp.text().await.unwrap_or_default());
        }

        let mut generated = Generated { text: String::new(), prompt_tokens: None, prefill: None, total: Duration::ZERO };
        let mut pending = Vec::new();
        while let Some(bytes) = resp.chunk().await? {
            pending.extend_from_slice(&bytes);
            while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let chunk: ChatChunk = serde_json::from_slice(&line).context("unexpected line from Ollama")?;
                if let Some(err) = chunk.error {
                    bail!("Ollama error: {err}");
                }
                if let Some(msg) = chunk.message.filter(|m| !m.content.is_empty()) {
                    on_text(&msg.content);
                    generated.text.push_str(&msg.content);
                }
                if chunk.done {
                    generated.prompt_tokens = chunk.prompt_eval_count;
                    generated.prefill = chunk.prompt_eval_duration.map(Duration::from_nanos);
                }
            }
        }
        generated.total = start.elapsed();
        Ok(generated)
    }
}
