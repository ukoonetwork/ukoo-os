//! Fren's face in the browser: one page, and a WebSocket that carries the conversation both ways.

use std::mem::discriminant;
#[cfg(not(windows))]
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use ukoo_protocol::{Face, Forgets, FromClient, OldMind, Pane, Secret, Setting, Shows, ToClient, VERSION};

use crate::body::rover::Brake;
use crate::memory::library::MOST_UPLOAD;
use crate::memory::vault;

/// Where `ukoo chat` and `ukoo talk` serve the page; `ukoo serve` takes any free port.
pub const PORT: u16 = 7700;
/// The Ukoo app's bundle identifier: the same as `app/tauri.conf.json`'s.
#[cfg_attr(windows, allow(dead_code))]
pub const APP: &str = "network.ukoo.Ukoo";
const PAGE: &str = include_str!("page.html");
/// What the page loads from the engine instead of other sites, with its type; NOTICES.md names their licences.
const FILES: [(&str, &str, &[u8]); 9] = [
    ("/rough.js", "text/javascript; charset=utf-8", include_bytes!("page/rough.js")),
    ("/fonts/archivo-latin.woff2", "font/woff2", include_bytes!("page/fonts/archivo-latin.woff2")),
    ("/fonts/archivo-latin-ext.woff2", "font/woff2", include_bytes!("page/fonts/archivo-latin-ext.woff2")),
    ("/fonts/martian-mono-latin.woff2", "font/woff2", include_bytes!("page/fonts/martian-mono-latin.woff2")),
    ("/fonts/martian-mono-latin-ext.woff2", "font/woff2", include_bytes!("page/fonts/martian-mono-latin-ext.woff2")),
    ("/fonts/kalam-latin.woff2", "font/woff2", include_bytes!("page/fonts/kalam-latin.woff2")),
    ("/fonts/kalam-latin-ext.woff2", "font/woff2", include_bytes!("page/fonts/kalam-latin-ext.woff2")),
    ("/fonts/kalam-bold-latin.woff2", "font/woff2", include_bytes!("page/fonts/kalam-bold-latin.woff2")),
    ("/fonts/kalam-bold-latin-ext.woff2", "font/woff2", include_bytes!("page/fonts/kalam-bold-latin-ext.woff2")),
];
/// What the page may run and reach: its own scripts, by hash, its own files and socket, and in the Ukoo app the app's
/// calls (`ipc:`). Pictures may come from anywhere; a script slipped into a caption or a link can't run.
static POLICY: LazyLock<String> = LazyLock::new(|| {
    let scripts: Vec<String> = inline_scripts(PAGE)
        .map(|script| format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script))))
        .collect();
    format!(
        "default-src 'self'; script-src 'self' {}; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https: http:; \
         font-src 'self'; connect-src 'self' ws://127.0.0.1:* ws://localhost:* ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'none'",
        scripts.join(" ")
    )
});
// The first of the close codes WebSocket leaves to applications: the client speaks another protocol.
const OTHER_PROTOCOL: u16 = 4000;
/// Longer than a page left open takes to connect again: it tries every 1.5 s.
const RECONNECTS: Duration = Duration::from_secs(2);
/// The most of a request's head read before an answer: a browser's is well under that.
const HEAD_MOST: usize = 16 * 1024;
/// How long a browser has to send a request's head.
const HEAD_WAIT: Duration = Duration::from_secs(5);
/// How long a file sent to the Library has to arrive, once its head has: 200 MB takes a few seconds on this computer.
const UPLOAD_WAIT: Duration = Duration::from_secs(120);

/// What the page sends: words typed into it, that someone is typing, a press of its wake or stop button, a Mind picked,
/// the voice picked or its speed or volume set, or a document asked for; the app's Go to sleep; or its Settings asked
/// for or changed.
pub enum FromPage {
    Said(String),
    Typing,
    Wake,
    /// Stop or Esc; `halted` if it stopped a body that was moving.
    Hush {
        halted: bool,
    },
    Mind(String),
    Speed(i8),
    Volume(f32),
    Voice(String),
    Sleep,
    /// The first conversation started or carried on, or left for later.
    FirstTalk(bool),
    /// `halted` if it stopped a body that was moving, as Stop does.
    Mute {
        halted: bool,
    },
    Unmute,
    /// The microphone alone switched on, or off; `halted` if switching it off stopped a body that was moving, as Mute does.
    Mic {
        on: bool,
        halted: bool,
    },
    /// Chatty mode switched on, or off.
    Chatty(bool),
    /// Sarcasm switched on, or off.
    Sarcasm(bool),
    /// The documents Fren keeps, for the page's list.
    Docs,
    /// One of them shown again.
    Open(i64),
    /// A plan's step, numbered from 1, or its smaller step `part`, ticked off, or back on when not `done`.
    Tick {
        doc: i64,
        step: usize,
        part: Option<usize>,
        done: bool,
    },
    /// A plan's step opened for smaller steps.
    Expand {
        doc: i64,
        step: usize,
    },
    /// An item of a plan's list, numbered from 1 as its card gives them, ticked off, or back on when not `done`.
    TickItem {
        doc: i64,
        list: usize,
        item: usize,
        done: bool,
    },
    Settings,
    Set(Setting),
    ForgetSpeech,
    /// A key for Exa's web search, to try and keep.
    WebKey(Secret),
    ForgetWebKey,
    /// The words Fren was taught, for Settings' list.
    Words,
    /// One of them forgotten.
    ForgetWord(String),
    /// Anything asked of the Library: its shelf, a file added, a document opened, read, marked, filed or studied.
    Library(FromClient),
    /// Anything asked of the Memory view: everything remembered, how its facts link up, one conversation, a search, or one
    /// memory forgotten.
    Memory(FromClient),
    /// A file sent for the Library from the page's Add a file, under its own name.
    Upload {
        name: String,
        bytes: Vec<u8>,
    },
    /// Setup's: download what Fren needs, as the person agreed, with the Mind they picked, by its file's name.
    Download(Option<String>),
    /// Setup's: what Fren calls the person.
    Name(String),
    /// Setup's: the system's privacy settings, opened at a pane.
    OpenSettings(Pane),
    /// Setup's: the person is through its screens.
    Finish,
    /// The newer Mind offered, downloaded.
    GetMind(String),
    /// A Mind to think with from now on, and what becomes of the one in charge until now.
    UseMind {
        file: String,
        old: OldMind,
    },
    DeleteMind(String),
}

#[derive(Clone)]
pub struct Page {
    events: broadcast::Sender<String>,
    /// What a page opened partway through needs: the conversation so far, then the latest state and status.
    replay: Arc<Mutex<Replay>>,
    /// Stop brakes here, as it's pressed: the chat loop reads the page only between replies.
    brake: Arc<OnceLock<Brake>>,
    door: Arc<Door>,
}

/// Who may open the page's socket. Any website open in a browser can reach 127.0.0.1, so only the page's own origin
/// gets in; and any program on the Mac can claim that origin, so `ukoo serve` also wants the token it made at its start.
struct Door {
    origins: [String; 2],
    token: Option<String>,
}

impl Door {
    fn new(port: u16, token: Option<String>) -> Self {
        Self { origins: [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")], token }
    }

    /// `query` is what follows the socket's path: `token=<token>` when there is one.
    fn lets_in(&self, origin: &str, query: Option<&str>) -> bool {
        let given = query.and_then(|query| query.strip_prefix("token="));
        self.origins.iter().any(|own| own == origin)
            && self.token.as_deref().is_none_or(|token| given.is_some_and(|given| same(given.as_bytes(), token.as_bytes())))
    }
}

/// Equal, compared in the same time whichever byte differs, so timing the refusals can't find the token a byte at a time.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |differ, (x, y)| differ | (x ^ y)) == 0
}

/// A token for `ukoo serve`'s page: 128 random bits, new at each start.
pub fn token() -> String {
    let mut bytes = [0u8; 16];
    vault::random(&mut bytes);
    vault::hex(&bytes)
}

fn offers_a_mind(event: &ToClient) -> bool {
    matches!(event, ToClient::MindNew { .. } | ToClient::MindDownload { .. } | ToClient::MindReady { .. })
}

#[derive(Default)]
struct Replay {
    log: Vec<ToClient>,
    latest: Vec<ToClient>,
}

// Enough of the conversation and the activity to fill the page after a reload.
const REPLAYED: usize = 300;

impl Replay {
    fn keep(&mut self, event: &ToClient) {
        match event {
            // What's on show stays until it's closed, so a page opened later shows it too; the camera's photo goes only to
            // the pages open as it's taken.
            ToClient::Hide => self.latest.retain(|kept| !matches!(kept, ToClient::Show(_))),
            ToClient::Show(card) if matches!(card.shows, Shows::Camera { .. }) => {
                self.latest.retain(|kept| !matches!(kept, ToClient::Show(_)))
            }
            ToClient::State { .. }
            | ToClient::Status { .. }
            | ToClient::Timing { .. }
            | ToClient::Show(_)
            | ToClient::Starting { .. }
            | ToClient::FirstTalk { .. } => {
                self.latest.retain(|kept| discriminant(kept) != discriminant(event));
                self.latest.push(event.clone());
            }
            ToClient::Reply { piece } => match self.log.last_mut() {
                Some(ToClient::Reply { piece: open }) => open.push_str(piece),
                _ => self.log.push(event.clone()),
            },
            ToClient::Started { .. } => self.latest.retain(|kept| !matches!(kept, ToClient::Starting { .. })),
            // Setup's latest word on each: a download going again ends its trouble, and a ready setup has neither.
            ToClient::Setup { ready, .. } => {
                let ready = *ready;
                self.latest.retain(|kept| match kept {
                    ToClient::Setup { .. } => false,
                    ToClient::Downloading { .. } | ToClient::SetupTrouble { .. } => !ready,
                    _ => true,
                });
                self.latest.push(event.clone());
            }
            ToClient::Downloading { .. } | ToClient::SetupTrouble { .. } => {
                self.latest.retain(|kept| !matches!(kept, ToClient::Downloading { .. } | ToClient::SetupTrouble { .. }));
                self.latest.push(event.clone());
            }
            // The newer Mind's offer as it last stood, until a Mind is picked.
            ToClient::MindNew { .. } | ToClient::MindDownload { .. } | ToClient::MindReady { .. } => {
                self.latest.retain(|kept| !offers_a_mind(kept));
                self.latest.push(event.clone());
            }
            ToClient::Said { .. } | ToClient::Meant { .. } | ToClient::ReplyEnd | ToClient::Note { .. } => self.log.push(event.clone()),
            // The documents, the settings, the taught words and the memory answer one page's ask; a page opened later
            // asks for its own, so the kept speech's size is never an old one, nor is what was forgotten.
            ToClient::Hello { .. }
            | ToClient::Pose(_)
            | ToClient::Docs { .. }
            | ToClient::Studied { .. }
            | ToClient::Settings { .. }
            | ToClient::WebKey { .. }
            | ToClient::Words { .. }
            | ToClient::Library { .. }
            | ToClient::Book { .. }
            | ToClient::Page { .. }
            | ToClient::FromPage { .. }
            | ToClient::Found { .. }
            | ToClient::Memory { .. }
            | ToClient::MemoryLinks { .. }
            | ToClient::Conversation { .. }
            | ToClient::Recalled { .. } => {}
            // Live words, read-along and a document opened or closed by Fren only make sense as they happen: a page opened
            // later has no `book` or `page` to show.
            ToClient::Hearing { .. }
            | ToClient::Saying { .. }
            | ToClient::At { .. }
            | ToClient::OpenBook { .. }
            | ToClient::CloseBook { .. } => {}
            // The microphone's check and the welcome card are for the page open as they happen.
            ToClient::Heard { .. } | ToClient::Welcome { .. } => {}
        }
        if self.log.len() > REPLAYED {
            self.log.drain(..self.log.len() - REPLAYED);
        }
    }

    fn all(&self) -> Vec<String> {
        self.log.iter().chain(&self.latest).map(json).collect()
    }
}

impl Page {
    /// Serves the page on 127.0.0.1 at `port`, or any free port at 0; with a token, a socket gets in only with it. What
    /// people type into the page comes out of the receiver.
    pub async fn serve(port: u16, token: Option<String>) -> Result<(Page, mpsc::UnboundedReceiver<FromPage>)> {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.with_context(|| format!("can't serve the page on 127.0.0.1:{port}"))?;
        let port = listener.local_addr()?.port();
        let (events, _) = broadcast::channel(512);
        let (to_chat, from_page) = mpsc::unbounded_channel();
        let replay = Arc::new(Mutex::new(Replay::default()));
        let page = Page { events, replay, brake: Arc::default(), door: Arc::new(Door::new(port, token)) };
        page.send(ToClient::State { state: Face::Idle });
        let serving = page.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(visit(stream, serving.clone(), to_chat.clone()));
            }
        });
        Ok((page, from_page))
    }

    /// Where the page is, without its token, so it can go in a note.
    pub fn origin(&self) -> &str {
        &self.door.origins[0]
    }

    /// The page's whole address: with a token, after a `#`, so only the page reads it and no request carries it.
    pub fn address(&self) -> String {
        match &self.door.token {
            Some(token) => format!("{}/#token={token}", self.origin()),
            None => format!("{}/", self.origin()),
        }
    }

    /// Unless a page connects in the next moment, as one left open does, opens the face in the Ukoo app when it's
    /// installed, or else in the browser.
    pub fn open_soon(&self) {
        if !cfg!(any(target_os = "macos", windows)) {
            return;
        }
        let page = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(RECONNECTS).await;
            if page.watched() {
                return;
            }
            let address = page.address();
            #[cfg(not(windows))]
            {
                let open = |args: &[&str]| Command::new("/usr/bin/open").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
                // `--page` tells the app to show this Fren instead of starting its own.
                if !open(&["-b", APP, "--args", "--page", &address]).await.is_ok_and(|status| status.success()) {
                    open(&[&address]).await.ok();
                }
            }
            // In the default browser: Explorer opens an address the way a click on a link does.
            #[cfg(windows)]
            Command::new("explorer.exe").arg(&address).status().await.ok();
        });
    }

    /// The body's brake, once one connects.
    pub fn brakes(&self, brake: Brake) {
        self.brake.set(brake).ok();
    }

    /// Whether any browser has the page open.
    pub fn watched(&self) -> bool {
        self.events.receiver_count() > 0
    }

    pub fn send(&self, event: ToClient) {
        let text = json(&event);
        self.replay.lock().unwrap().keep(&event);
        self.events.send(text).ok();
    }

    /// A Mind was picked: a page opened from now on isn't offered the newer one.
    pub fn forget_mind_offer(&self) {
        self.replay.lock().unwrap().latest.retain(|kept| !offers_a_mind(kept));
    }

    /// What the page is sent from here on, as an open page reads it.
    #[cfg(test)]
    pub(crate) fn sent(&self) -> broadcast::Receiver<String> {
        self.events.subscribe()
    }
}

/// Reads a request's head to the blank line that ends it, given HEAD_WAIT and at most HEAD_MOST bytes: the head, and what
/// of the body came with it.
async fn read_head(stream: &mut TcpStream) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let reading = async {
        let (mut head, mut piece) = (Vec::new(), [0u8; 2048]);
        loop {
            if let Some(end) = head.windows(4).position(|four| four == b"\r\n\r\n") {
                let body = head.split_off(end + 4);
                return Ok((head, body));
            }
            let n = stream.read(&mut piece).await?;
            if n == 0 || head.len() + n > HEAD_MOST {
                return Err(std::io::Error::other("no whole request head"));
            }
            head.extend_from_slice(&piece[..n]);
        }
    };
    tokio::time::timeout(HEAD_WAIT, reading).await.map_err(|_| std::io::Error::other("no request head in time"))?
}

/// A request's path and query, and a header's value, from its head.
struct Head {
    target: String,
    headers: Vec<(String, String)>,
}

impl Head {
    fn parse(head: &[u8]) -> Option<Head> {
        let head = std::str::from_utf8(head).ok()?;
        let mut lines = head.split("\r\n");
        let target = lines.next()?.split(' ').nth(1)?.to_string();
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
            .collect();
        Some(Head { target, headers })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(own, _)| own == name).map(|(_, value)| value.as_str())
    }
}

/// `%`-escapes undone, as the page's encodeURIComponent wrote them; none if they don't make UTF-8.
fn unescaped(text: &str) -> Option<String> {
    let (bytes, mut out, mut i) = (text.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(text.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What an upload to the Library is answered with, before its file is added: the file, or the status to refuse it with.
fn upload_allowed(door: &Door, head: &Head) -> Result<(String, usize), &'static str> {
    let query = head.target.split_once('?').map(|(_, query)| query);
    if !door.lets_in(head.header("origin").unwrap_or(""), query) {
        return Err("403 Forbidden");
    }
    let name = head.header("x-ukoo-name").and_then(unescaped).filter(|name| !name.trim().is_empty()).ok_or("400 Bad Request")?;
    let length: usize = head.header("content-length").and_then(|length| length.parse().ok()).ok_or("400 Bad Request")?;
    if length > MOST_UPLOAD {
        return Err("413 Content Too Large");
    }
    let kind = std::path::Path::new(&name).extension().and_then(|kind| kind.to_str()).unwrap_or_default().to_lowercase();
    if !["pdf", "docx"].contains(&kind.as_str()) {
        return Err("415 Unsupported Media Type");
    }
    Ok((name, length))
}

/// A file sent to the Library from the page: answered 202 once it's all here, and handed to the chat to add.
async fn upload(mut stream: TcpStream, door: &Door, to_chat: mpsc::UnboundedSender<FromPage>) {
    let Ok((head, mut body)) = read_head(&mut stream).await else { return };
    let allowed = Head::parse(&head).ok_or("400 Bad Request").and_then(|head| upload_allowed(door, &head));
    let status = match allowed {
        Ok((name, length)) => {
            let reading = async {
                let mut piece = vec![0u8; 64 * 1024];
                while body.len() < length {
                    let n = stream.read(&mut piece).await?;
                    if n == 0 {
                        return Err(std::io::Error::other("the file stopped short"));
                    }
                    body.extend_from_slice(&piece[..n.min(length - body.len())]);
                }
                Ok(())
            };
            match tokio::time::timeout(UPLOAD_WAIT, reading).await {
                Ok(Ok(())) => {
                    body.truncate(length);
                    to_chat.send(FromPage::Upload { name, bytes: body }).ok();
                    "202 Accepted"
                }
                _ => "400 Bad Request",
            }
        }
        Err(status) => status,
    };
    stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.ok();
    stream.shutdown().await.ok();
}

fn json(event: &ToClient) -> String {
    serde_json::to_string(event).expect("every message has a JSON form")
}

/// The text of each script written into a page, as a browser hashes it for the policy; not those loaded by `src`.
fn inline_scripts(page: &str) -> impl Iterator<Item = &str> {
    page.split("<script").skip(1).filter_map(|rest| {
        let (tag, after) = rest.split_once('>')?;
        let (script, _) = after.split_once("</script>")?;
        (!tag.contains("src=")).then_some(script)
    })
}

/// The answer to a request that isn't the socket's or an upload's: the page, one of its files, or 404.
fn answer(head: &[u8]) -> Vec<u8> {
    let target = std::str::from_utf8(head).ok().and_then(|head| head.strip_prefix("GET ")).and_then(|rest| rest.split(' ').next());
    let path = target.unwrap_or_default().split(['?', '#']).next().unwrap_or_default();
    let found = match path {
        "/" => Some(("text/html; charset=utf-8", PAGE.as_bytes())),
        _ => FILES.iter().find(|(name, ..)| *name == path).map(|&(_, kind, bytes)| (kind, bytes)),
    };
    let Some((kind, body)) = found else {
        return b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    };
    let policy =
        if path == "/" { format!("Content-Security-Policy: {}\r\nReferrer-Policy: no-referrer\r\n", *POLICY) } else { String::new() };
    let mut reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         {policy}Connection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    reply.extend_from_slice(body);
    reply
}

/// One connection from the browser: the page itself, or the WebSocket the page opens back.
async fn visit(mut stream: TcpStream, page: Page, to_chat: mpsc::UnboundedSender<FromPage>) {
    let mut start = [0u8; 16];
    let Ok(n) = stream.peek(&mut start).await else { return };
    let start = &start[..n];
    if start.starts_with(b"POST /library") {
        return upload(stream, &page.door, to_chat).await;
    }
    if !start.starts_with(b"GET /talk") {
        // Closed with its request unread, the socket is reset, which drops what of the page hasn't been sent yet.
        if let Ok((head, _)) = read_head(&mut stream).await {
            stream.write_all(&answer(&head)).await.ok();
            stream.shutdown().await.ok();
        }
        return;
    }
    let door = page.door.clone();
    #[allow(clippy::result_large_err)] // tungstenite's handshake callback fixes the error type.
    let own_page = move |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let origin = request.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or("");
        if door.lets_in(origin, request.uri().query()) {
            Ok(response)
        } else {
            let mut refused = ErrorResponse::new(Some("only Fren's own page can connect".into()));
            *refused.status_mut() = StatusCode::FORBIDDEN;
            Err(refused)
        }
    };
    let Ok(socket) = tokio_tungstenite::accept_hdr_async(stream, own_page).await else { return };
    let (mut sink, mut source) = socket.split();
    let mut events = page.events.subscribe();
    let replay = page.replay.lock().unwrap().all();
    for event in std::iter::once(json(&ToClient::Hello { protocol: VERSION })).chain(replay) {
        if sink.send(Frame::Text(event.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => {
                    if sink.send(Frame::Text(event.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            frame = source.next() => match frame {
                Some(Ok(Frame::Text(text))) => {
                    let Ok(message) = serde_json::from_str::<FromClient>(text.as_str()) else { continue };
                    let from = match message {
                        FromClient::Hello { protocol } if protocol != VERSION => {
                            let reason = format!("speaks protocol {VERSION}").into();
                            sink.send(Frame::Close(Some(CloseFrame { code: CloseCode::from(OTHER_PROTOCOL), reason }))).await.ok();
                            break;
                        }
                        FromClient::Hello { .. } => continue,
                        FromClient::Say { text } => FromPage::Said(text),
                        FromClient::Typing => FromPage::Typing,
                        FromClient::Wake => FromPage::Wake,
                        FromClient::FirstTalk { go } => FromPage::FirstTalk(go),
                        FromClient::Hush => FromPage::Hush { halted: page.brake.get().is_some_and(|brake| brake.stop(Instant::now())) },
                        FromClient::Mind { name } => FromPage::Mind(name),
                        FromClient::Speed { value } => FromPage::Speed(value),
                        FromClient::Volume { value } => FromPage::Volume(value),
                        FromClient::Voice { name } => FromPage::Voice(name),
                        FromClient::Sleep => FromPage::Sleep,
                        FromClient::Mute => FromPage::Mute { halted: page.brake.get().is_some_and(|brake| brake.stop(Instant::now())) },
                        FromClient::Unmute => FromPage::Unmute,
                        FromClient::Mic { on } => {
                            FromPage::Mic { on, halted: !on && page.brake.get().is_some_and(|brake| brake.stop(Instant::now())) }
                        }
                        FromClient::Chatty { on } => FromPage::Chatty(on),
                        FromClient::Sarcasm { on } => FromPage::Sarcasm(on),
                        FromClient::Docs => FromPage::Docs,
                        FromClient::Open { doc } => FromPage::Open(doc),
                        FromClient::Done { doc, step, part } => FromPage::Tick { doc, step, part, done: true },
                        FromClient::Undone { doc, step, part } => FromPage::Tick { doc, step, part, done: false },
                        FromClient::Expand { doc, step } => FromPage::Expand { doc, step },
                        FromClient::Tick { doc, list, item, done } => FromPage::TickItem { doc, list, item, done },
                        FromClient::Settings => FromPage::Settings,
                        FromClient::Set(setting) => FromPage::Set(setting),
                        FromClient::Forget { what: Forgets::Speech } => FromPage::ForgetSpeech,
                        FromClient::Forget { what: Forgets::WebKey } => FromPage::ForgetWebKey,
                        FromClient::WebKey { key } => FromPage::WebKey(key),
                        FromClient::Words => FromPage::Words,
                        FromClient::ForgetWord { word } => FromPage::ForgetWord(word),
                        FromClient::GetMind { file } => FromPage::GetMind(file),
                        FromClient::UseMind { file, old } => FromPage::UseMind { file, old },
                        FromClient::DeleteMind { file } => FromPage::DeleteMind(file),
                        FromClient::Library
                        | FromClient::Add { .. }
                        | FromClient::OpenBook { .. }
                        | FromClient::Read { .. }
                        | FromClient::Mark { .. }
                        | FromClient::Unmark { .. }
                        | FromClient::File { .. }
                        | FromClient::RenameBook { .. }
                        | FromClient::RemoveBook { .. }
                        | FromClient::Study { .. }
                        | FromClient::Answer { .. }
                        | FromClient::Find { .. }
                        | FromClient::CloseBook { .. }
                        | FromClient::Hear { .. } => FromPage::Library(message),
                        FromClient::Memory
                        | FromClient::MemoryLinks
                        | FromClient::OpenConversation { .. }
                        | FromClient::Recall { .. }
                        | FromClient::ForgetFact { .. }
                        | FromClient::ForgetConversation { .. }
                        | FromClient::ForgetReminder { .. } => FromPage::Memory(message),
                        FromClient::Download { mind } => FromPage::Download(mind),
                        FromClient::Name { name } => FromPage::Name(name),
                        FromClient::OpenSettings { pane } => FromPage::OpenSettings(pane),
                        FromClient::Finish => FromPage::Finish,
                        // Closed on one page, it closes on all of them; the chat needn't know.
                        FromClient::Hide => {
                            page.send(ToClient::Hide);
                            continue;
                        }
                    };
                    to_chat.send(from).ok();
                }
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ukoo_protocol::{Card, FirstTalk, KeepFor, KeyResult, Need, Needed, Pose, Step, WebSearch};

    #[tokio::test]
    async fn a_browser_gets_the_whole_page_and_a_clean_close() {
        let (page, _typed) = Page::serve(0, None).await.unwrap();
        let mut stream = TcpStream::connect(page.origin().trim_start_matches("http://")).await.unwrap();
        let request = b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nUser-Agent: Mozilla/5.0\r\nAccept: text/html\r\n\r\n";
        stream.write_all(request).await.unwrap();
        let mut reply = Vec::new();
        // A request left unread made the close a reset: an error here, and on a slower link a page cut short.
        stream.read_to_end(&mut reply).await.expect("the connection ends cleanly");
        assert!(reply.ends_with(PAGE.as_bytes()), "the whole page arrives");
    }

    /// What a browser's GET of `path` gets back, head and body.
    async fn get(page: &Page, path: &str) -> String {
        let mut stream = TcpStream::connect(page.origin().trim_start_matches("http://")).await.unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).await.unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).await.unwrap();
        String::from_utf8_lossy(&reply).into_owned()
    }

    #[tokio::test]
    async fn the_page_and_its_files_come_from_the_engine() {
        let (page, _typed) = Page::serve(0, None).await.unwrap();
        assert!(get(&page, "/").await.contains(&format!("\r\nContent-Security-Policy: {}\r\n", *POLICY)));
        let rough = get(&page, "/rough.js").await;
        assert!(
            rough.starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/javascript") && rough.contains("rough"),
            "{:?}",
            rough.lines().next()
        );
        assert!(get(&page, "/fonts/kalam-latin.woff2").await.contains("\r\nContent-Type: font/woff2\r\n"));
        assert!(get(&page, "/fonts/../page.rs").await.starts_with("HTTP/1.1 404"));
        assert!(get(&page, "/nothing").await.starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn the_page_loads_its_scripts_and_fonts_only_from_the_engine() {
        let served = |path: &str| FILES.iter().any(|(name, ..)| *name == path);
        let sources: Vec<&str> =
            PAGE.split("<script").skip(1).filter_map(|rest| rest.split_once('>')?.0.split_once("src=\"")?.1.split('"').next()).collect();
        assert_eq!(sources, ["/rough.js"]);
        let fonts: Vec<&str> = PAGE.split("url(").skip(1).filter_map(|rest| rest.split(')').next()).collect();
        assert!(fonts.len() == 8 && fonts.iter().all(|font| served(font)), "{fonts:?}");
        assert!(!PAGE.contains("<link"), "no stylesheet from another site");
        assert_eq!((inline_scripts(PAGE).count(), POLICY.matches("'sha256-").count()), (3, 3));
    }

    /// Sends `head` and `body` to the page's server: the status it answers with, and what reached the chat.
    async fn sent(token: Option<&str>, head: &str, body: &[u8]) -> (String, Option<FromPage>) {
        let (page, mut from_page) = Page::serve(0, token.map(String::from)).await.unwrap();
        let mut stream = TcpStream::connect(page.origin().trim_start_matches("http://")).await.unwrap();
        let mut request = head.replace("{origin}", page.origin()).into_bytes();
        request.extend_from_slice(body);
        stream.write_all(&request).await.unwrap();
        let mut reply = Vec::new();
        // A refused file is left unread, so the close may come as a reset once the answer is in.
        stream.read_to_end(&mut reply).await.ok();
        let status = String::from_utf8_lossy(&reply).lines().next().unwrap_or_default().to_string();
        (status, from_page.try_recv().ok())
    }

    #[tokio::test]
    async fn a_file_sent_from_the_page_reaches_the_chat_whole() {
        let file = vec![7u8; 100_000];
        let head = format!(
            "POST /library?token=4f2a HTTP/1.1\r\nOrigin: {{origin}}\r\nX-Ukoo-Name: lecture%204.pdf\r\nContent-Length: {}\r\n\r\n",
            file.len()
        );
        let (status, chat) = sent(Some("4f2a"), &head, &file).await;
        assert_eq!(status, "HTTP/1.1 202 Accepted");
        match chat {
            Some(FromPage::Upload { name, bytes }) => assert_eq!((name.as_str(), bytes.len()), ("lecture 4.pdf", file.len())),
            _ => panic!("no file reached the chat"),
        }
    }

    #[tokio::test]
    async fn a_file_is_refused_from_another_site_without_the_token_too_big_or_not_a_document() {
        let ask = |origin: &str, token: &str, name: &str, length: usize| {
            format!("POST /library?token={token} HTTP/1.1\r\nOrigin: {origin}\r\nX-Ukoo-Name: {name}\r\nContent-Length: {length}\r\n\r\n")
        };
        for (head, refused) in [
            (ask("https://example.com", "4f2a", "notes.pdf", 3), "403"),
            (ask("{origin}", "4f2b", "notes.pdf", 3), "403"),
            (ask("{origin}", "4f2a", "notes.pdf", MOST_UPLOAD + 1), "413"),
            (ask("{origin}", "4f2a", "budget.xlsx", 3), "415"),
        ] {
            let (status, chat) = sent(Some("4f2a"), &head, b"abc").await;
            assert!(status.starts_with(&format!("HTTP/1.1 {refused}")), "{head}: {status}");
            assert!(chat.is_none(), "{head}");
        }
    }

    #[test]
    fn a_name_sent_escaped_is_read_back() {
        assert_eq!(unescaped("lecture%204%20%E2%80%93%20elasticity.pdf").as_deref(), Some("lecture 4 \u{2013} elasticity.pdf"));
        assert_eq!(unescaped("bad%zz.pdf"), None);
    }

    #[test]
    fn the_page_speaks_the_engines_protocol() {
        assert!(PAGE.contains(&format!("const PROTOCOL = {VERSION};")), "page.html and protocol::VERSION differ");
    }

    #[test]
    fn every_id_on_the_page_is_its_own() {
        let mut seen = std::collections::HashSet::new();
        for id in PAGE.split(" id=\"").skip(1).filter_map(|rest| rest.split('"').next()) {
            assert!(seen.insert(id), "two elements have the id {id}, so a click meant for one goes to the other");
        }
    }

    /// How the page knows each message; one added to the protocol doesn't compile here until it's named.
    fn kind(event: &ToClient) -> &'static str {
        match event {
            ToClient::Hello { .. } => "hello",
            ToClient::State { .. } => "state",
            ToClient::Said { .. } => "said",
            ToClient::Hearing { .. } => "hearing",
            ToClient::Meant { .. } => "meant",
            ToClient::Reply { .. } => "reply",
            ToClient::Saying { .. } => "saying",
            ToClient::ReplyEnd => "reply_end",
            ToClient::Note { .. } => "note",
            ToClient::Status { .. } => "status",
            ToClient::Timing { .. } => "timing",
            ToClient::Starting { .. } => "starting",
            ToClient::Started { .. } => "started",
            ToClient::Show(_) => "show",
            ToClient::Pose(_) => "pose",
            ToClient::Hide => "hide",
            ToClient::Studied { .. } => "studied",
            ToClient::Docs { .. } => "docs",
            ToClient::Settings { .. } => "settings",
            ToClient::WebKey { .. } => "web_key",
            ToClient::Words { .. } => "words",
            ToClient::Library { .. } => "library",
            ToClient::Book { .. } => "book",
            ToClient::Page { .. } => "page",
            ToClient::At { .. } => "at",
            ToClient::OpenBook { .. } => "open_book",
            ToClient::CloseBook { .. } => "close_book",
            ToClient::FromPage { .. } => "from_page",
            ToClient::Found { .. } => "found",
            ToClient::Memory { .. } => "memory",
            ToClient::MemoryLinks { .. } => "memory_links",
            ToClient::Conversation { .. } => "conversation",
            ToClient::Recalled { .. } => "recalled",
            ToClient::Setup { .. } => "setup",
            ToClient::Downloading { .. } => "downloading",
            ToClient::SetupTrouble { .. } => "setup_trouble",
            ToClient::Heard { .. } => "heard",
            ToClient::Welcome { .. } => "welcome",
            ToClient::FirstTalk { .. } => "first_talk",
            ToClient::MindNew { .. } => "mind_new",
            ToClient::MindDownload { .. } => "mind_download",
            ToClient::MindReady { .. } => "mind_ready",
        }
    }

    #[test]
    fn the_page_handles_every_message_the_engine_sends() {
        let card =
            Card { shows: Shows::Image { src: String::new() }, title: String::new(), caption: String::new(), source: None, link: None };
        let status = ToClient::Status {
            mind: String::new(),
            memory: String::new(),
            body: String::new(),
            voice: String::new(),
            voiced: false,
            minds: Vec::new(),
            mind_files: Vec::new(),
            mind_offers: Vec::new(),
            speed: None,
            volume: None,
            voices: Vec::new(),
            speaks_as: None,
            muted: false,
            mic_off: false,
            chatty: false,
        };
        let every = [
            ToClient::Hello { protocol: VERSION },
            ToClient::State { state: Face::Idle },
            ToClient::Said { text: String::new() },
            ToClient::Hearing { text: String::new() },
            ToClient::Meant { text: String::new(), heard: Vec::new() },
            ToClient::Reply { piece: String::new() },
            ToClient::Saying { upto: 0, ms: 0 },
            ToClient::ReplyEnd,
            ToClient::Note { text: String::new() },
            status,
            ToClient::Timing { recall_ms: 0, first_word_ms: None, first_sound_ms: None, done_ms: 0 },
            ToClient::Starting { step: Step::Mind, took_ms: 0, left_ms: 0 },
            ToClient::Started { took_ms: 0 },
            ToClient::Show(card),
            ToClient::Pose(Pose { x: 0.0, y: 0.0, yaw: 0.0 }),
            ToClient::Hide,
            ToClient::Studied { book: 0, kind: String::new(), pages: [0, 0], right: 0, of: 0, missed: Vec::new() },
            ToClient::Docs { docs: Vec::new() },
            ToClient::Settings {
                keep_speech: true,
                keep_speech_for: KeepFor::Month,
                kept_speech_bytes: 0,
                voice_guard: true,
                only_me: false,
                look_up_unasked: true,
                sight: false,
                teach_turns_pages: false,
                sarcasm: false,
                web_search: WebSearch::None,
            },
            ToClient::WebKey { result: KeyResult::Saved },
            ToClient::Words { words: Vec::new() },
            ToClient::Library { books: Vec::new(), folders: Vec::new(), tags: Vec::new() },
            ToClient::Book {
                book: 0,
                title: String::new(),
                format: String::new(),
                pages: 0,
                page: 0,
                contents: Vec::new(),
                marks: Vec::new(),
            },
            ToClient::Page { book: 0, page: 0, heading: String::new(), picture: None, parts: Vec::new(), marks: Vec::new() },
            ToClient::At { book: 0, page: 0, part: 0, mode: ukoo_protocol::Mode::Read, upto: None, ms: None },
            ToClient::OpenBook { book: 0 },
            ToClient::CloseBook { book: 0 },
            ToClient::FromPage { book: 0, cites: Vec::new() },
            ToClient::Found { text: String::new(), hits: Vec::new() },
            ToClient::Memory {
                profile: Vec::new(),
                profile_at: None,
                called: None,
                facts: Vec::new(),
                reminders: Vec::new(),
                conversations: Vec::new(),
            },
            ToClient::MemoryLinks { links: Vec::new() },
            ToClient::Conversation { conversation: 0, lines: Vec::new(), facts: Vec::new(), reminders: Vec::new(), docs: Vec::new() },
            ToClient::Recalled { text: String::new(), facts: Vec::new(), conversations: Vec::new(), docs: Vec::new() },
            ToClient::Setup {
                parts: Vec::new(),
                download_bytes: 0,
                disk_bytes: 0,
                free_bytes: 0,
                stops: Vec::new(),
                ready: false,
                name: None,
                voice: None,
                minds: Vec::new(),
                mind: None,
            },
            ToClient::Downloading {
                part: Need::Mind,
                done_bytes: 0,
                total_bytes: 0,
                all_done_bytes: 0,
                all_bytes: 0,
                bytes_per_s: 0,
                left_ms: 0,
            },
            ToClient::SetupTrouble { text: String::new(), retry_ms: None },
            ToClient::Heard { level: 0.0, microphone: String::new(), silent: false },
            ToClient::Welcome { name: None, keeps_speech: false },
            ToClient::FirstTalk { state: FirstTalk::Ready, step: 0, steps: 4 },
            ToClient::MindNew { name: String::new(), file: String::new(), bytes: 0, using: String::new() },
            ToClient::MindDownload { file: String::new(), percent: 0 },
            ToClient::MindReady { file: String::new() },
        ];
        for event in &every {
            let kind = kind(event);
            assert_eq!(serde_json::to_value(event).unwrap()["type"], kind);
            assert!(PAGE.contains(&format!("case \"{kind}\"")), "page.html doesn't handle {kind}");
        }
    }

    #[test]
    fn only_its_own_page_gets_in() {
        let door = Door::new(7700, None);
        assert!(door.lets_in("http://127.0.0.1:7700", None) && door.lets_in("http://localhost:7700", None));
        assert!(!door.lets_in("https://example.com", None), "another website");
        assert!(!door.lets_in("http://127.0.0.1:7701", None), "another port");
        assert!(!door.lets_in("", None), "no origin at all");
    }

    #[test]
    fn with_a_token_only_its_own_page_with_the_token_gets_in() {
        let door = Door::new(54321, Some("4f2a".into()));
        assert!(door.lets_in("http://127.0.0.1:54321", Some("token=4f2a")));
        for query in [None, Some(""), Some("token="), Some("token=4f2b"), Some("token=4f2a0"), Some("x=1&token=4f2a")] {
            assert!(!door.lets_in("http://127.0.0.1:54321", query), "{query:?}");
        }
        assert!(!door.lets_in("https://example.com", Some("token=4f2a")), "the token from another website");
    }

    #[test]
    fn a_token_is_128_random_bits_new_each_time() {
        let (one, two) = (token(), token());
        assert_eq!(one.len(), 32);
        assert!(one.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(one, two);
    }

    #[test]
    fn the_app_and_the_engine_agree_on_its_identifier() {
        let config = include_str!("../../../app/tauri.conf.json");
        assert!(config.contains(&format!("\"identifier\": \"{APP}\"")), "page::APP and app/tauri.conf.json differ");
    }

    #[test]
    fn a_page_opened_late_gets_the_conversation_so_far() {
        let card =
            Card { shows: Shows::Camera { src: "data:,".into() }, title: String::new(), caption: String::new(), source: None, link: None };
        let mut replay = Replay::default();
        for event in [
            ToClient::State { state: Face::Thinking },
            ToClient::Said { text: "Hi.".into() },
            ToClient::Reply { piece: "Hey".into() },
            ToClient::Reply { piece: " there.".into() },
            ToClient::ReplyEnd,
            ToClient::Show(card),
            ToClient::Hide,
            ToClient::Pose(Pose { x: 1.0, y: 2.0, yaw: 0.0 }),
            ToClient::State { state: Face::Idle },
        ] {
            replay.keep(&event);
        }
        let expected = [
            r#"{"type":"said","text":"Hi."}"#,
            r#"{"type":"reply","piece":"Hey there."}"#,
            r#"{"type":"reply_end"}"#,
            r#"{"type":"state","state":"idle"}"#,
        ];
        assert_eq!(replay.all(), expected, "the reply in one piece, the latest state, nothing closed or moving");
    }

    #[test]
    fn a_page_opened_late_gets_no_live_words_or_read_along() {
        let mut replay = Replay::default();
        for event in [
            ToClient::Hearing { text: "What's the weather".into() },
            ToClient::Said { text: "What's the weather?".into() },
            ToClient::Reply { piece: "Hot and dry.".into() },
            ToClient::Saying { upto: 12, ms: 900 },
        ] {
            replay.keep(&event);
        }
        let expected = [r#"{"type":"said","text":"What's the weather?"}"#, r#"{"type":"reply","piece":"Hot and dry."}"#];
        assert_eq!(replay.all(), expected, "what was said, shown whole");
    }

    #[test]
    fn a_page_opened_while_fren_starts_gets_the_step_under_way() {
        let mut replay = Replay::default();
        replay.keep(&ToClient::Starting { step: Step::Voice, took_ms: 900, left_ms: 12_000 });
        replay.keep(&ToClient::Starting { step: Step::Mind, took_ms: 4_000, left_ms: 9_000 });
        assert_eq!(replay.all(), [r#"{"type":"starting","step":"mind","took_ms":4000,"left_ms":9000}"#], "the latest only");
        replay.keep(&ToClient::Started { took_ms: 13_100 });
        assert!(replay.all().is_empty(), "nothing once Fren has started");
    }

    #[test]
    fn a_page_opened_during_setup_gets_where_it_stands() {
        let setup = |ready| ToClient::Setup {
            parts: vec![Needed { part: Need::Voice, bytes: 10, done: ready }],
            download_bytes: 10,
            disk_bytes: 20,
            free_bytes: 100,
            stops: Vec::new(),
            ready,
            name: None,
            voice: None,
            minds: Vec::new(),
            mind: None,
        };
        let downloading = |done_bytes| ToClient::Downloading {
            part: Need::Voice,
            done_bytes,
            total_bytes: 10,
            all_done_bytes: done_bytes,
            all_bytes: 10,
            bytes_per_s: 5,
            left_ms: 1_000,
        };
        let trouble = ToClient::SetupTrouble { text: "No internet connection.".into(), retry_ms: Some(5_000) };
        let mut replay = Replay::default();
        for event in
            [setup(false), downloading(2), trouble.clone(), ToClient::Heard { level: 0.4, microphone: "Mic".into(), silent: false }]
        {
            replay.keep(&event);
        }
        assert_eq!(replay.all(), [json(&setup(false)), json(&trouble)], "the trouble replaces the download it stopped; no hearing");
        replay.keep(&downloading(6));
        assert_eq!(replay.all(), [json(&setup(false)), json(&downloading(6))], "going again ends the trouble");
        replay.keep(&setup(true));
        assert_eq!(replay.all(), [json(&setup(true))], "ready: nothing downloading");
    }

    #[test]
    fn a_camera_photo_goes_only_to_pages_open_now() {
        let card = |shows| Card { shows, title: String::new(), caption: String::new(), source: None, link: None };
        let mut replay = Replay::default();
        replay.keep(&ToClient::Show(card(Shows::Image { src: "https://a/lion.jpg".into() })));
        assert_eq!(replay.all().len(), 1, "a picture stays for a page opened later");
        replay.keep(&ToClient::Show(card(Shows::Camera { src: "data:image/jpeg;base64,AAAA".into() })));
        assert!(replay.all().is_empty(), "the photo isn't kept, and the picture before it is gone");
    }
}
