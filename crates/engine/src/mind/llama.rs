//! The client for the models Fren runs: the Mind, memory search and sight. Each runs in a llama.cpp server of its own on
//! this computer (`server`), started when it's first asked for; what goes over the wire is `wire`'s.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::json;
use ukoo_core::Message;

use super::server::{self, Lease, Servers};
pub use super::wire::ChatOpts;
use super::wire::{self, Files, Kind, Line};
use crate::setup::plan::MINDS;

/// Where a Mind that isn't one of Ukoo's own goes, under ~/.ukoo, as `<name>.gguf`.
pub const MINDS_FOLDER: &str = "models/minds";
const CONNECT_WITHIN: Duration = Duration::from_secs(5);
// Per read, not per reply, and generous: a model loaded cold on a swapping Mac can take a minute to say anything.
const SILENT_FOR_AT_MOST: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    servers: Arc<Servers>,
    /// ~/.ukoo, which holds the models and llama.cpp.
    folder: PathBuf,
    /// In tests, a Mind whose replies are written beforehand.
    #[cfg(test)]
    script: Option<Arc<std::sync::Mutex<Script>>>,
    /// In live evals, what keeps them from filling the Mac (`guard`).
    #[cfg(test)]
    guard: Option<Arc<super::guard::Guard>>,
    /// In the example writer, every request sent and the text that came back.
    #[cfg(test)]
    recorded: Option<Recorded>,
}

/// Every request a recording client sent, with the text that came back.
#[cfg(test)]
pub type Recorded = Arc<std::sync::Mutex<Vec<(Vec<Message>, String)>>>;

/// A Mind for tests: it writes the replies given, in order, and keeps every request it was sent.
#[cfg(test)]
#[derive(Default)]
pub struct Script {
    pub replies: std::collections::VecDeque<String>,
    /// Each request's messages, as (role, content); an unload is kept among them as ("unload", the Mind's name).
    pub sent: Vec<Vec<(&'static str, String)>>,
    /// How long it says each reply took to write.
    pub writing: Option<Duration>,
}

pub struct Generated {
    pub text: String,
    pub prompt_tokens: Option<u64>,
    pub prefill: Option<Duration>,
    pub writing: Option<Duration>,
}

/// The name as its file's: without ":latest", and with the colon Windows refuses made a dash.
pub fn stem(name: &str) -> String {
    server::file_safe(name.strip_suffix(":latest").unwrap_or(name))
}

/// Whether two names are the same Mind: "ufren:0.1-4b" is the one in "ufren-0.1-4b.gguf".
pub fn same(a: &str, b: &str) -> bool {
    stem(a) == stem(b)
}

impl Client {
    /// The models under `folder` (~/.ukoo), run by its llama.cpp.
    pub fn new(folder: &Path) -> Result<Self> {
        Ok(Self {
            // A proxy configured for the office network must not intercept localhost calls.
            http: reqwest::Client::builder().no_proxy().connect_timeout(CONNECT_WITHIN).read_timeout(SILENT_FOR_AT_MOST).build()?,
            servers: Arc::new(Servers::new(folder)),
            folder: folder.to_path_buf(),
            #[cfg(test)]
            script: None,
            #[cfg(test)]
            guard: None,
            #[cfg(test)]
            recorded: None,
        })
    }

    /// The client a live eval uses: this computer's models, through a guard that waits its turn and pauses when memory
    /// runs low (`guard`).
    #[cfg(test)]
    pub fn for_evals() -> Client {
        let mut client = Client::new(&crate::ukoo_folder()).unwrap();
        client.guard = Some(Arc::default());
        client
    }

    /// This client, keeping every request it sends and what came back.
    #[cfg(test)]
    pub fn recording(mut self) -> (Client, Recorded) {
        let recorded = Arc::new(std::sync::Mutex::new(Vec::new()));
        self.recorded = Some(recorded.clone());
        (self, recorded)
    }

    /// A client that never starts a server: chat writes `replies` in order, and embeddings are all one vector.
    #[cfg(test)]
    pub fn scripted(replies: &[&str]) -> (Client, Arc<std::sync::Mutex<Script>>) {
        let script =
            Arc::new(std::sync::Mutex::new(Script { replies: replies.iter().map(ToString::to_string).collect(), ..Script::default() }));
        let mut client = Client::new(&std::env::temp_dir().join("ukoo-scripted")).unwrap();
        client.script = Some(script.clone());
        (client, script)
    }

    /// What `name` is and where its files are: one of Ukoo's own as setup placed it, or any other Mind's GGUF in
    /// MINDS_FOLDER.
    pub fn files(&self, name: &str) -> (Kind, Files) {
        match MINDS.iter().find(|mind| same(mind.name, name)) {
            Some(mind) => (
                mind.kind,
                Files { model: self.folder.join(mind.model), projector: mind.projector.map(|projector| self.folder.join(projector)) },
            ),
            None => (Kind::Talk, Files { model: self.folder.join(MINDS_FOLDER).join(format!("{}.gguf", stem(name))), projector: None }),
        }
    }

    /// The Minds that can talk on this computer, by name, in order.
    pub fn minds(&self) -> Vec<String> {
        let Ok(files) = std::fs::read_dir(self.folder.join(MINDS_FOLDER)) else { return Vec::new() };
        let mut minds: Vec<String> = files
            .flatten()
            .filter_map(|file| file.file_name().to_str()?.strip_suffix(".gguf").map(str::to_string))
            .map(|stem| {
                MINDS.iter().find(|mind| mind.kind == Kind::Talk && same(mind.name, &stem)).map_or(stem, |mind| mind.name.to_string())
            })
            .collect();
        minds.sort();
        minds
    }

    /// Fails, saying how to get it, when `name`'s files aren't on this computer.
    pub fn has(&self, name: &str) -> Result<()> {
        #[cfg(test)]
        if self.script.is_some() {
            return Ok(());
        }
        let (_, files) = self.files(name);
        for file in [Some(&files.model), files.projector.as_ref()].into_iter().flatten() {
            if !file.is_file() {
                bail!("{name} isn't here ({}); `ukoo setup` gets it", file.display());
            }
        }
        Ok(())
    }

    /// How big `model`'s files are, in bytes; none if they aren't here.
    #[cfg(test)]
    pub fn on_disk(&self, model: &str) -> Option<u64> {
        let (_, files) = self.files(model);
        [Some(&files.model), files.projector.as_ref()].into_iter().flatten().map(|file| file.metadata().ok().map(|m| m.len())).sum()
    }

    /// The models with a server running, with the size of their files.
    pub fn loaded(&self) -> Vec<(String, u64)> {
        self.servers.running()
    }

    /// Stops `model`'s server, so its memory is free now; the next request starts it again.
    pub async fn unload(&self, model: &str) -> Result<()> {
        #[cfg(test)]
        if let Some(script) = &self.script {
            script.lock().unwrap().sent.push(vec![("unload", model.to_string())]);
            return Ok(());
        }
        self.servers.stop(&stem(model)).await;
        Ok(())
    }

    async fn ready(&self, model: &str) -> Result<Lease> {
        let (kind, files) = self.files(model);
        self.servers.ready(&self.http, &stem(model), kind, &files).await
    }

    /// Whether the Mind can think before it answers, as Qwen3's can: Fren turns that off.
    pub async fn thinks(&self, model: &str) -> Result<bool> {
        #[cfg(test)]
        if self.script.is_some() {
            return Ok(false);
        }
        let server = self.ready(model).await?;
        let props: serde_json::Value =
            self.http.get(server.url("/props")).bearer_auth(server.key()).send().await?.error_for_status()?.json().await?;
        Ok(wire::thinks(&props))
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
        let server = self.ready(model).await?;
        let resp = self.http.post(server.url("/v1/embeddings")).bearer_auth(server.key()).json(&json!({ "input": inputs })).send().await?;
        let (status, body) = (resp.status(), resp.text().await?);
        if !status.is_success() {
            bail!("memory search's {model} answered {status}: {}", wire::refusal(&body));
        }
        wire::vectors(&body).with_context(|| format!("unexpected embeddings from {model}"))
    }

    /// Streams the reply, handing each piece to `on_text` as it arrives. A prompt too long for the Mind's context loses
    /// its oldest messages until it fits, as Ollama's did.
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
            return Ok(Generated { text, prompt_tokens: None, prefill: None, writing: script.writing });
        }
        #[cfg(test)]
        if let Some(guard) = &self.guard {
            guard.before(self, model).await;
        }
        let generated = self.stream(model, messages, opts, &mut on_text).await;
        #[cfg(test)]
        if let (Some(recorded), Ok(generated)) = (&self.recorded, &generated) {
            recorded.lock().unwrap().push((messages.to_vec(), generated.text.clone()));
        }
        if opts.unload_after {
            self.unload(model).await?;
        }
        generated
    }

    async fn stream(&self, model: &str, messages: &[Message], opts: &ChatOpts, on_text: &mut impl FnMut(&str)) -> Result<Generated> {
        let server = self.ready(model).await?;
        let mut sent = std::borrow::Cow::Borrowed(messages);
        let mut resp = loop {
            let body = wire::chat_body(&sent, opts);
            let resp = self.http.post(server.url("/v1/chat/completions")).bearer_auth(server.key()).json(&body).send().await?;
            if resp.status().is_success() {
                break resp;
            }
            let (status, body) = (resp.status(), resp.text().await?);
            match wire::too_long(&body).then(|| wire::without_oldest(&sent)).flatten() {
                Some(fewer) => sent = std::borrow::Cow::Owned(fewer),
                None => bail!("{model} answered {status}: {}", wire::refusal(&body)),
            }
        };
        if sent.len() < messages.len() {
            eprintln!("{model}'s context was full: {} earlier messages were left out.", messages.len() - sent.len());
        }
        let mut generated = Generated { text: String::new(), prompt_tokens: None, prefill: None, writing: None };
        let mut pending = Vec::new();
        while let Some(bytes) = resp.chunk().await? {
            pending.extend_from_slice(&bytes);
            while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                match wire::line(&String::from_utf8_lossy(&line)) {
                    Line::Piece { text, counts } => {
                        if !text.is_empty() {
                            on_text(&text);
                            generated.text.push_str(&text);
                        }
                        if let Some(counts) = counts {
                            generated.prompt_tokens = Some(counts.prompt_tokens());
                            generated.prefill = Some(counts.prefill());
                            generated.writing = Some(counts.writing());
                        }
                    }
                    Line::Done => return Ok(generated),
                    Line::Error(error) => bail!("{model}: {error}"),
                    Line::Nothing => {}
                }
            }
        }
        Ok(generated)
    }
}
