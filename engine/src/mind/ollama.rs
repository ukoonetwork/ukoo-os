use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ukoo_core::Message;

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
}

/// A Mind for tests: it writes the replies given, in order, and keeps every request it was sent.
#[cfg(test)]
#[derive(Default)]
pub struct Script {
    pub replies: std::collections::VecDeque<String>,
    /// Each request's messages, as (role, content).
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

impl Client {
    pub fn new(base: &str) -> Result<Self> {
        Ok(Self {
            // A proxy configured for the office network must not intercept localhost calls.
            http: reqwest::Client::builder().no_proxy().connect_timeout(CONNECT_WITHIN).read_timeout(SILENT_FOR_AT_MOST).build()?,
            base: base.trim_end_matches('/').to_string(),
            #[cfg(test)]
            script: None,
        })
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
        #[derive(Deserialize)]
        struct Embedded {
            embeddings: Vec<Vec<f32>>,
        }
        let resp = self
            .http
            .post(self.url("/api/embed"))
            .json(&json!({ "model": model, "input": inputs, "keep_alive": KEEP_ALIVE }))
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
