//! What Fren sends llama.cpp's server and reads back, with no I/O: the server's command line, the body of a request,
//! the lines of a streamed reply and what an error says.

use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use ukoo_core::Message;
use ukoo_core::contract::NUM_CTX;

use super::budget::Budget;

/// What a model's server is for, which decides how it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Talk,
    Embed,
    Sight,
}

/// A model's files on disk: sight's has its picture reader beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub model: PathBuf,
    pub projector: Option<PathBuf>,
}

/// What a request asks of the Mind.
pub struct ChatOpts {
    pub num_predict: i32,
    pub think: Option<bool>,
    /// The JSON schema the reply must keep, when it must.
    pub format: Option<Value>,
    pub temperature: f32,
    pub repeat_penalty: Option<f32>,
    /// Stop the model's server once this reply is written, so it leaves memory at once.
    pub unload_after: bool,
}

// Tokens: when the history drops its oldest messages, the rest is reused from the cache, shifted, not read again. Every
// 4th turn read the whole history again (one talk replayed: 5,520 → 2,852 tokens read in 39 turns, slides 0.5–1.2 s → 0.13 s).
const CACHE_REUSE: u32 = 64;
// The photo is about 1,100 tokens and the prompt and note 200 more; a smaller context leaves more room beside the Mind.
pub const SIGHT_CTX: u32 = 2048;
// memory search reads a whole piece in one pass, so its batch holds the longest it gets.
const EMBED_CTX: u32 = 2048;

/// How long a server keeps its model with nothing asked, as Ollama's keep_alive did: then it sleeps, out of memory,
/// and wakes at the next request. Sight's goes soonest, so its 1.9 GB isn't held all day.
pub fn idle(kind: Kind) -> Duration {
    match kind {
        Kind::Talk | Kind::Embed => Duration::from_secs(30 * 60),
        Kind::Sight => Duration::from_secs(5 * 60),
    }
}

/// The server's command line, after its program: listening on this computer only, behind `key`, with no web page and no
/// downloads of its own. The Mind samples as UFren's Modelfile did under Ollama: top-k 20, top-p 0.8, no min-p, no
/// repeat penalty. When `locked`, its weights are kept in memory.
pub fn args(kind: Kind, files: &Files, port: u16, key: &str, budget: Budget, locked: bool) -> Vec<String> {
    let mut args: Vec<String> = vec!["-m".into(), files.model.display().to_string()];
    let ctx = match kind {
        Kind::Talk => NUM_CTX,
        Kind::Embed => EMBED_CTX,
        Kind::Sight => SIGHT_CTX,
    };
    for (flag, value) in [
        ("--host", "127.0.0.1".to_string()),
        ("--port", port.to_string()),
        ("--api-key", key.to_string()),
        ("--ctx-size", ctx.to_string()),
        ("--parallel", "1".to_string()),
        ("--sleep-idle-seconds", idle(kind).as_secs().to_string()),
    ] {
        args.extend([flag.to_string(), value]);
    }
    args.extend(["--no-webui", "--no-slots", "--offline"].map(String::from));
    match kind {
        Kind::Talk => {
            for (flag, value) in [
                ("--cache-ram", budget.prompt_cache_mib().to_string()),
                ("--cache-reuse", CACHE_REUSE.to_string()),
                ("--top-k", "20".into()),
                ("--top-p", "0.8".into()),
            ] {
                args.extend([flag.to_string(), value]);
            }
            args.extend(["--min-p", "0", "--repeat-penalty", "1"].map(String::from));
            if budget.mind_reads_weights_from_the_file() {
                args.push("--no-repack".into());
            }
            if locked {
                args.extend(["--load-mode", "mmap+mlock"].map(String::from));
            }
        }
        Kind::Embed => {
            let batch = EMBED_CTX.to_string();
            args.extend(["--embeddings".to_string(), "--batch-size".into(), batch.clone(), "--ubatch-size".into(), batch]);
        }
        Kind::Sight => {
            if let Some(projector) = &files.projector {
                args.extend(["--mmproj".to_string(), projector.display().to_string()]);
            }
        }
    }
    args
}

/// The body of a chat request: `messages` as Ollama would have laid them out (`collate`), streamed.
pub fn chat_body(messages: &[Message], opts: &ChatOpts) -> Value {
    let messages: Vec<Value> = ukoo_core::collate::collate(messages).iter().map(message).collect();
    let mut body = json!({
        "messages": messages,
        "stream": true,
        "max_tokens": opts.num_predict,
        "temperature": opts.temperature,
    });
    if let Some(penalty) = opts.repeat_penalty {
        body["repeat_penalty"] = json!(penalty);
    }
    if let Some(schema) = opts.format.as_ref().filter(|schema| !schema.is_null()) {
        body["response_format"] = json!({ "type": "json_schema", "json_schema": { "name": "reply", "schema": schema } });
    }
    if opts.think == Some(false) {
        body["chat_template_kwargs"] = json!({ "enable_thinking": false });
    }
    body
}

/// One message, with its pictures first as the chat format carries them.
fn message(message: &Message) -> Value {
    if message.images.is_empty() {
        return json!({ "role": message.role, "content": message.content });
    }
    let mut parts: Vec<Value> = message
        .images
        .iter()
        .map(|image| json!({ "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{image}") } }))
        .collect();
    parts.push(json!({ "type": "text", "text": message.content }));
    json!({ "role": message.role, "content": parts })
}

/// What a line of a streamed reply holds.
#[derive(Debug, PartialEq)]
pub enum Line {
    /// A piece of the reply, and the counts that come with the last one.
    Piece {
        text: String,
        counts: Option<Counts>,
    },
    Done,
    Error(String),
    /// A blank line, or one that isn't data.
    Nothing,
}

/// What the server counted for a reply.
#[derive(Debug, Default, PartialEq, Deserialize)]
pub struct Counts {
    /// Prompt tokens read for this request; the ones it kept from an earlier request are `cache_n`.
    #[serde(default)]
    pub prompt_n: u64,
    #[serde(default)]
    pub cache_n: u64,
    #[serde(default)]
    pub prompt_ms: f64,
    #[serde(default)]
    pub predicted_ms: f64,
}

impl Counts {
    /// The whole prompt, as Ollama counted it: what was read and what was kept.
    pub fn prompt_tokens(&self) -> u64 {
        self.prompt_n + self.cache_n
    }

    pub fn prefill(&self) -> Duration {
        Duration::from_secs_f64(self.prompt_ms.max(0.0) / 1000.0)
    }

    pub fn writing(&self) -> Duration {
        Duration::from_secs_f64(self.predicted_ms.max(0.0) / 1000.0)
    }
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    timings: Option<Counts>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    delta: Delta,
}

#[derive(Default, Deserialize)]
struct Delta {
    content: Option<String>,
}

/// Reads one line of a streamed reply.
pub fn line(line: &str) -> Line {
    let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else { return Line::Nothing };
    if data == "[DONE]" {
        return Line::Done;
    }
    let Ok(chunk) = serde_json::from_str::<Chunk>(data) else { return Line::Error(format!("unexpected line: {data}")) };
    if let Some(error) = chunk.error {
        return Line::Error(said(&error));
    }
    let text = chunk.choices.into_iter().filter_map(|choice| choice.delta.content).collect();
    Line::Piece { text, counts: chunk.timings }
}

/// What an error the server sent says.
fn said(error: &Value) -> String {
    error["message"].as_str().map_or_else(|| error.to_string(), str::to_string)
}

/// Whether a refused request was too long for the server's context, from the body of its answer.
pub fn too_long(body: &str) -> bool {
    serde_json::from_str::<Value>(body).is_ok_and(|answer| answer["error"]["type"] == "exceed_context_size_error")
}

/// What a refused request's answer says, for the error Fren reports.
pub fn refusal(body: &str) -> String {
    serde_json::from_str::<Value>(body).map_or_else(|_| body.trim().to_string(), |answer| said(&answer["error"]))
}

/// The messages with the oldest one gone that isn't a system message or the newest, as Ollama dropped them to fit its
/// context; none when nothing is left to drop.
pub fn without_oldest(messages: &[Message]) -> Option<Vec<Message>> {
    let last = messages.len().checked_sub(1)?;
    let oldest = messages[..last].iter().position(|m| m.role != "system")?;
    let mut fewer = messages.to_vec();
    fewer.remove(oldest);
    Some(fewer)
}

#[derive(Deserialize)]
struct Embedded {
    data: Vec<Vector>,
}

#[derive(Deserialize)]
struct Vector {
    index: usize,
    embedding: Vec<f32>,
}

/// The vectors of an embedding answer, in the order their texts were sent.
pub fn vectors(body: &str) -> anyhow::Result<Vec<Vec<f32>>> {
    let mut data = serde_json::from_str::<Embedded>(body)?.data;
    data.sort_by_key(|vector| vector.index);
    Ok(data.into_iter().map(|vector| vector.embedding).collect())
}

/// Whether a model's chat template takes `enable_thinking`, as Qwen3's do: then a reply goes without thinking.
pub fn thinks(props: &Value) -> bool {
    props["chat_template"].as_str().is_some_and(|template| template.contains("enable_thinking"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> ChatOpts {
        ChatOpts { num_predict: 200, think: None, format: None, temperature: 0.0, repeat_penalty: None, unload_after: false }
    }

    fn files() -> Files {
        Files { model: "/m/ufren.gguf".into(), projector: None }
    }

    fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        args.iter().position(|arg| arg == flag).map(|at| args[at + 1].as_str())
    }

    #[test]
    fn the_mind_listens_here_only_behind_a_key_with_its_cache_capped() {
        let args = args(Kind::Talk, &files(), 4321, "k", Budget::for_memory(16 << 30), false);
        assert_eq!(after(&args, "-m"), Some("/m/ufren.gguf"));
        assert_eq!(after(&args, "--host"), Some("127.0.0.1"));
        assert_eq!(after(&args, "--port"), Some("4321"));
        assert_eq!(after(&args, "--api-key"), Some("k"));
        assert_eq!(after(&args, "--ctx-size"), Some("4096"), "the context Fren's requests always used");
        assert_eq!(after(&args, "--cache-ram"), Some("2048"));
        assert_eq!(after(&args, "--cache-reuse"), Some("64"));
        assert_eq!(after(&args, "--sleep-idle-seconds"), Some("1800"));
        assert_eq!((after(&args, "--top-k"), after(&args, "--top-p"), after(&args, "--min-p")), (Some("20"), Some("0.8"), Some("0")));
        for flag in ["--no-webui", "--no-slots", "--offline"] {
            assert!(args.iter().any(|arg| arg == flag), "{flag}");
        }
        assert!(!args.iter().any(|arg| arg == "--embeddings"));
        assert!(!args.iter().any(|arg| arg == "--no-repack"), "a roomy computer keeps llama.cpp's faster copy");
    }

    #[test]
    fn on_a_small_computer_only_the_mind_skips_the_second_copy_of_its_weights_and_keeps_a_smaller_cache() {
        let lean = Budget::for_memory(8 << 30);
        let talk = args(Kind::Talk, &files(), 1, "k", lean, false);
        assert!(talk.iter().any(|arg| arg == "--no-repack"));
        assert_eq!(after(&talk, "--cache-ram"), Some("256"));
        for kind in [Kind::Embed, Kind::Sight] {
            assert!(!args(kind, &files(), 1, "k", lean, false).iter().any(|arg| arg == "--no-repack"), "{kind:?}");
        }
    }

    #[test]
    fn only_the_mind_is_locked_in_memory() {
        let load =
            |kind, locked| after(&args(kind, &files(), 1, "k", Budget::for_memory(8 << 30), locked), "--load-mode").map(str::to_string);
        assert_eq!(load(Kind::Talk, true).as_deref(), Some("mmap+mlock"));
        assert_eq!([load(Kind::Talk, false), load(Kind::Embed, true), load(Kind::Sight, true)], [None, None, None]);
    }

    #[test]
    fn memory_search_embeds_and_sight_reads_pictures() {
        let embed = args(Kind::Embed, &files(), 1, "k", Budget::for_memory(8 << 30), false);
        assert!(embed.iter().any(|arg| arg == "--embeddings"));
        assert_eq!(after(&embed, "--ubatch-size"), Some("2048"), "a piece is read in one pass");
        let sight = Files { model: "/m/eyes.gguf".into(), projector: Some("/m/eyes-projector.gguf".into()) };
        let sight = args(Kind::Sight, &sight, 1, "k", Budget::for_memory(8 << 30), false);
        assert_eq!(after(&sight, "--mmproj"), Some("/m/eyes-projector.gguf"));
        assert_eq!((after(&sight, "--ctx-size"), after(&sight, "--sleep-idle-seconds")), (Some("2048"), Some("300")));
        assert!(!sight.iter().any(|arg| arg == "--cache-ram"));
    }

    #[test]
    fn a_request_says_what_ollamas_did() {
        let messages = [Message::system("Be Fren.".into()), Message::user("Hi.".into()), Message::user("Still there?".into())];
        let schema = json!({ "type": "object" });
        let asked = ChatOpts { format: Some(schema.clone()), think: Some(false), repeat_penalty: Some(1.15), ..opts() };
        let body = chat_body(&messages, &asked);
        assert_eq!(
            body["messages"],
            json!([{ "role": "system", "content": "Be Fren." }, { "role": "user", "content": "Hi.\n\nStill there?" }])
        );
        assert_eq!((body["stream"].clone(), body["max_tokens"].clone()), (json!(true), json!(200)));
        assert_eq!(body["response_format"]["json_schema"]["schema"], schema);
        assert_eq!(body["chat_template_kwargs"], json!({ "enable_thinking": false }));
        assert_eq!(body["repeat_penalty"].as_f64().map(|p| (p * 100.0).round()), Some(115.0));
        let plain = chat_body(&messages, &ChatOpts { format: Some(Value::Null), ..opts() });
        for absent in ["response_format", "chat_template_kwargs", "repeat_penalty"] {
            assert!(plain.get(absent).is_none(), "{absent}");
        }
    }

    #[test]
    fn a_photo_goes_before_its_question() {
        let body = chat_body(&[Message::showing("What's there?".into(), "QUJD".into())], &opts());
        assert_eq!(
            body["messages"][0]["content"],
            json!([
                { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,QUJD" } },
                { "type": "text", "text": "What's there?" },
            ])
        );
    }

    #[test]
    fn a_streamed_reply_is_read_piece_by_piece() {
        assert_eq!(line(r#"data: {"choices":[{"delta":{"content":"{\"say"}}]}"#), Line::Piece { text: "{\"say".into(), counts: None });
        let last = line(
            r#"data: {"choices":[],"timings":{"prompt_n":26,"cache_n":2387,"prompt_ms":41.5,"predicted_n":30,"predicted_ms":510.25}}"#,
        );
        let Line::Piece { text, counts: Some(counts) } = last else { panic!("{last:?}") };
        assert_eq!((text.as_str(), counts.prompt_tokens()), ("", 2413), "counted as Ollama did: the whole prompt");
        assert_eq!((counts.prefill(), counts.writing()), (Duration::from_micros(41_500), Duration::from_micros(510_250)));
        assert_eq!(line("data: [DONE]"), Line::Done);
        assert_eq!((line(""), line(": keep-alive")), (Line::Nothing, Line::Nothing));
        assert_eq!(line(r#"data: {"error":{"code":500,"message":"it broke"}}"#), Line::Error("it broke".into()));
    }

    #[test]
    fn a_prompt_too_long_for_the_context_is_told_apart() {
        let refused = r#"{"error":{"code":400,"message":"request (6215 tokens) exceeds the available context size (4096 tokens), try increasing it","type":"exceed_context_size_error"}}"#;
        assert!(too_long(refused));
        assert!(refusal(refused).starts_with("request (6215 tokens)"));
        assert!(!too_long(r#"{"error":{"code":400,"message":"bad","type":"invalid_request_error"}}"#));
        assert_eq!(refusal("not json"), "not json");
    }

    #[test]
    fn the_oldest_talk_goes_first_and_the_newest_line_stays() {
        let messages = [Message::system("S".into()), Message::user("a".into()), Message::assistant("b".into()), Message::user("c".into())];
        let fewer = without_oldest(&messages).unwrap();
        assert_eq!(fewer.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(), ["S", "b", "c"]);
        let fewest = without_oldest(&without_oldest(&fewer).unwrap());
        assert!(fewest.is_none(), "the system message and the newest line are all that's left");
        assert!(without_oldest(&[]).is_none());
    }

    #[test]
    fn vectors_come_back_in_the_order_sent() {
        let body = r#"{"data":[{"index":1,"embedding":[0.0,1.0]},{"index":0,"embedding":[1.0,0.0]}]}"#;
        assert_eq!(vectors(body).unwrap(), vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
    }

    #[test]
    fn a_mind_that_can_think_is_told_by_its_template() {
        assert!(thinks(&json!({ "chat_template": "{%- if enable_thinking is defined and enable_thinking is false %}" })));
        assert!(!thinks(&json!({ "chat_template": "{%- for message in messages %}" })));
        assert!(!thinks(&json!({})));
    }
}
