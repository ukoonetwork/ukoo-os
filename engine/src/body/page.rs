//! Fren's face in the browser: one page, and a WebSocket that carries the conversation both ways.

use std::mem::discriminant;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use ukoo_protocol::{Face, Forgets, FromClient, Setting, Shows, ToClient, VERSION};

use crate::body::phones::{self, Entry, Fresh, Kept, Phones};
use crate::body::rover::Brake;
use crate::memory::vault;

/// Where `ukoo chat` and `ukoo talk` serve the page; `ukoo serve` takes any free port.
pub const PORT: u16 = 7700;
/// The Ukoo app's bundle identifier: the same as `app/tauri.conf.json`'s.
pub const APP: &str = "network.ukoo.Ukoo";
const PAGE: &str = include_str!("page.html");
// The first of the close codes WebSocket leaves to applications: the client speaks another protocol.
const OTHER_PROTOCOL: u16 = 4000;
/// Longer than a page left open takes to connect again: it tries every 1.5 s.
const RECONNECTS: Duration = Duration::from_secs(2);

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
    /// `halted` if it stopped a body that was moving, as Stop does.
    Mute {
        halted: bool,
    },
    Unmute,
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
    Settings,
    Set(Setting),
    ForgetSpeech,
    /// What's kept of phones changed, as JSON for the memory's settings.
    KeepPhones(String),
}

#[derive(Clone)]
pub struct Page {
    events: broadcast::Sender<String>,
    /// What a page opened partway through needs: the conversation so far, then the latest state and status.
    replay: Arc<Mutex<Replay>>,
    /// Stop brakes here, as it's pressed: the chat loop reads the page only between replies.
    brake: Arc<OnceLock<Brake>>,
    door: Arc<Door>,
    /// What only the Mac's own pages hear: the phones and the pair code.
    mac: broadcast::Sender<String>,
    phones: Arc<Mutex<Phones>>,
    /// Where phones reach the page while they may: the Mac's Wi-Fi address, and what accepts them there.
    lan: Arc<Mutex<Option<Lan>>>,
    /// A phone's id to disconnect it, or None for every phone.
    kicked: broadcast::Sender<Option<String>>,
    to_chat: mpsc::UnboundedSender<FromPage>,
}

struct Lan {
    origin: String,
    accepting: JoinHandle<()>,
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
            && self.token.as_deref().is_none_or(|token| given.is_some_and(|given| phones::same(given.as_bytes(), token.as_bytes())))
    }
}

/// A token for `ukoo serve`'s page: 128 random bits, new at each start.
pub fn token() -> String {
    let mut bytes = [0u8; 16];
    vault::random(&mut bytes);
    vault::hex(&bytes)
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
            ToClient::State { .. } | ToClient::Status { .. } | ToClient::Timing { .. } | ToClient::Show(_) | ToClient::Starting { .. } => {
                self.latest.retain(|kept| discriminant(kept) != discriminant(event));
                self.latest.push(event.clone());
            }
            ToClient::Reply { piece } => match self.log.last_mut() {
                Some(ToClient::Reply { piece: open }) => open.push_str(piece),
                _ => self.log.push(event.clone()),
            },
            ToClient::Started { .. } => self.latest.retain(|kept| !matches!(kept, ToClient::Starting { .. })),
            ToClient::Said { .. } | ToClient::ReplyEnd | ToClient::Note { .. } => self.log.push(event.clone()),
            // The list of documents and the settings answer one page's ask; a page opened later asks for its own, so
            // the kept speech's size is never an old one.
            ToClient::Hello { .. } | ToClient::Pose(_) | ToClient::Docs { .. } | ToClient::Settings { .. } => {}
            // Only the Mac's pages hear of phones, as they change, and a token goes to its phone alone.
            ToClient::Phones { .. } | ToClient::Paired { .. } => {}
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
    /// Serves the page on 127.0.0.1 at `port`, or any free port at 0; with a token, a socket gets in only with it. Phones
    /// reach it on the Wi-Fi at PORT while `kept` lets them. What people type into the page comes out of the receiver.
    pub async fn serve(port: u16, token: Option<String>, kept: Kept) -> Result<(Page, mpsc::UnboundedReceiver<FromPage>)> {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.with_context(|| format!("can't serve the page on 127.0.0.1:{port}"))?;
        let port = listener.local_addr()?.port();
        let (events, _) = broadcast::channel(512);
        let (mac, _) = broadcast::channel(16);
        let (kicked, _) = broadcast::channel(16);
        let (to_chat, from_page) = mpsc::unbounded_channel();
        let replay = Arc::new(Mutex::new(Replay::default()));
        let on = kept.on;
        let page = Page {
            events,
            replay,
            brake: Arc::default(),
            door: Arc::new(Door::new(port, token)),
            mac,
            phones: Arc::new(Mutex::new(Phones::new(kept))),
            lan: Arc::default(),
            kicked,
            to_chat,
        };
        page.send(ToClient::State { state: Face::Idle });
        if on {
            page.open_lan();
        }
        let serving = page.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(visit(stream, serving.clone(), false));
            }
        });
        Ok((page, from_page))
    }

    /// Starts taking phones on the Wi-Fi, unless it already does or the Mac has no Wi-Fi address.
    // Not async: a socket's future would then hold the futures of the sockets it accepts, and couldn't be sent.
    fn open_lan(&self) {
        if self.lan.lock().unwrap().is_some() {
            return;
        }
        let Some(ip) = wifi_address() else { return };
        let bound = std::net::TcpListener::bind((ip, PORT)).and_then(|listener| {
            listener.set_nonblocking(true)?;
            TcpListener::from_std(listener)
        });
        let listener = match bound {
            Ok(listener) => listener,
            Err(e) => {
                self.send(ToClient::Note { text: format!("Phones can't reach Fren: {ip}:{PORT} is taken ({e}).") });
                return;
            }
        };
        let serving = self.clone();
        let accepting = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(visit(stream, serving.clone(), true));
            }
        });
        let origin = format!("http://{ip}:{PORT}");
        let mut lan = self.lan.lock().unwrap();
        match lan.as_ref() {
            // Another page turned phones on meanwhile.
            Some(_) => accepting.abort(),
            None => *lan = Some(Lan { origin, accepting }),
        }
    }

    fn close_lan(&self) {
        if let Some(lan) = self.lan.lock().unwrap().take() {
            lan.accepting.abort();
        }
        self.kicked.send(None).ok();
    }

    fn lan_origin(&self) -> Option<String> {
        self.lan.lock().unwrap().as_ref().map(|lan| lan.origin.clone())
    }

    fn phones_listed(&self) -> String {
        let address = self.lan_origin();
        json(&self.phones.lock().unwrap().listed(address, Instant::now()))
    }

    /// Tells the Mac's pages what changed, and the memory what to keep.
    fn phones_changed(&self) {
        self.mac.send(self.phones_listed()).ok();
        let kept = serde_json::to_string(self.phones.lock().unwrap().kept()).expect("what's kept of phones has a JSON form");
        self.to_chat.send(FromPage::KeepPhones(kept)).ok();
    }

    /// A pairing message from one of the Mac's own pages.
    fn pairing(&self, message: FromClient) {
        let now = Instant::now();
        match message {
            FromClient::Phones { on } => {
                self.phones.lock().unwrap().turn(on, Fresh::new(), now);
                if on {
                    self.open_lan();
                } else {
                    self.close_lan();
                }
                self.phones_changed();
            }
            FromClient::PairCode => {
                let on = self.phones.lock().unwrap().on();
                if on {
                    // The Wi-Fi may have come back since phones were turned on.
                    self.open_lan();
                }
                self.phones.lock().unwrap().new_code(Fresh::new(), now);
                self.mac.send(self.phones_listed()).ok();
            }
            FromClient::Unpair { id } if self.phones.lock().unwrap().unpair(&id) => {
                self.kicked.send(Some(id)).ok();
                self.phones_changed();
            }
            _ => {}
        }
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
        if !cfg!(target_os = "macos") {
            return;
        }
        let page = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(RECONNECTS).await;
            if page.watched() {
                return;
            }
            let address = page.address();
            let open = |args: &[&str]| Command::new("/usr/bin/open").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
            // `--page` tells the app to show this Fren instead of starting its own.
            if !open(&["-b", APP, "--args", "--page", &address]).await.is_ok_and(|status| status.success()) {
                open(&[&address]).await.ok();
            }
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
}

/// The Mac's address on its network: the one it would send from, found without sending anything.
fn wifi_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // TEST-NET-1: never answers, and a UDP connect only picks the route.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// Now in RFC 3339, to the second.
fn now_at() -> String {
    jiff::Timestamp::from_second(jiff::Timestamp::now().as_second()).expect("now is a time").to_string()
}

/// Who a socket is: one of the Mac's own pages, or a phone by its id.
enum Visitor {
    Mac,
    Phone { id: String, token: Option<String> },
}

fn json(event: &ToClient) -> String {
    serde_json::to_string(event).expect("every message has a JSON form")
}

/// One connection from the browser: the page itself, or the WebSocket the page opens back.
/// `from_wifi`: it came to the Wi-Fi address, so it's a phone whatever it says it is.
async fn visit(mut stream: TcpStream, page: Page, from_wifi: bool) {
    let mut start = [0u8; 16];
    let Ok(n) = stream.peek(&mut start).await else { return };
    let start = &start[..n];
    if !start.starts_with(b"GET /talk") {
        let reply = if start.starts_with(b"GET / ") {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{PAGE}",
                PAGE.len()
            )
        } else {
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
        };
        stream.write_all(reply.as_bytes()).await.ok();
        return;
    }
    let agent = |request: &Request| request.headers().get("user-agent").and_then(|a| a.to_str().ok()).unwrap_or("").to_string();
    let origin = |request: &Request| request.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or("").to_string();
    let mut visitor = None;
    #[allow(clippy::result_large_err)] // tungstenite's handshake callback fixes the error type.
    let at_the_door = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        visitor = if !from_wifi {
            page.door.lets_in(&origin(request), request.uri().query()).then_some(Visitor::Mac)
        } else if page.lan_origin().is_some_and(|own| own == origin(request)) {
            let entry = page.phones.lock().unwrap().enter(request.uri().query(), &agent(request), &now_at(), Fresh::new(), Instant::now());
            match entry {
                Entry::Known(id) => Some(Visitor::Phone { id, token: None }),
                Entry::Paired { id, token } => Some(Visitor::Phone { id, token: Some(token) }),
                Entry::Refused => None,
            }
        } else {
            None
        };
        if visitor.is_some() {
            Ok(response)
        } else {
            let mut refused = ErrorResponse::new(Some("only Fren's own page can connect".into()));
            *refused.status_mut() = StatusCode::FORBIDDEN;
            Err(refused)
        }
    };
    let accepted = tokio_tungstenite::accept_hdr_async(stream, at_the_door).await;
    // A wrong code may have replaced the one the Mac shows.
    if from_wifi && visitor.is_none() {
        page.mac.send(page.phones_listed()).ok();
    }
    let (Ok(socket), Some(visitor)) = (accepted, visitor) else { return };
    let (mut sink, mut source) = socket.split();
    let mut events = page.events.subscribe();
    let mut mac = page.mac.subscribe();
    let mut kicked = page.kicked.subscribe();
    let mut hello = vec![json(&ToClient::Hello { protocol: VERSION })];
    match &visitor {
        Visitor::Phone { token: Some(token), .. } => hello.push(json(&ToClient::Paired { token: token.clone() })),
        Visitor::Phone { .. } => {}
        Visitor::Mac => hello.push(page.phones_listed()),
    }
    if matches!(visitor, Visitor::Phone { .. }) {
        // Paired, or seen again.
        page.phones_changed();
    }
    let replay = page.replay.lock().unwrap().all();
    for event in hello.into_iter().chain(replay) {
        if sink.send(Frame::Text(event.into())).await.is_err() {
            return;
        }
    }
    let phone = match &visitor {
        Visitor::Phone { id, .. } => Some(id.clone()),
        Visitor::Mac => None,
    };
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
            event = mac.recv(), if phone.is_none() => match event {
                Ok(event) => {
                    if sink.send(Frame::Text(event.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            gone = kicked.recv(), if phone.is_some() => match gone {
                Ok(None) => break,
                Ok(Some(id)) if phone.as_ref() == Some(&id) => break,
                Ok(Some(_)) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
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
                        // Only the Mac's own pages let phones in.
                        FromClient::Phones { .. } | FromClient::PairCode | FromClient::Unpair { .. } => {
                            if phone.is_none() {
                                page.pairing(message);
                            }
                            continue;
                        }
                        FromClient::Say { text } => FromPage::Said(text),
                        FromClient::Typing => FromPage::Typing,
                        FromClient::Wake => FromPage::Wake,
                        FromClient::Hush => FromPage::Hush { halted: page.brake.get().is_some_and(|brake| brake.stop(Instant::now())) },
                        FromClient::Mind { name } => FromPage::Mind(name),
                        FromClient::Speed { value } => FromPage::Speed(value),
                        FromClient::Volume { value } => FromPage::Volume(value),
                        FromClient::Voice { name } => FromPage::Voice(name),
                        FromClient::Sleep => FromPage::Sleep,
                        FromClient::Mute => FromPage::Mute { halted: page.brake.get().is_some_and(|brake| brake.stop(Instant::now())) },
                        FromClient::Unmute => FromPage::Unmute,
                        FromClient::Docs => FromPage::Docs,
                        FromClient::Open { doc } => FromPage::Open(doc),
                        FromClient::Done { doc, step, part } => FromPage::Tick { doc, step, part, done: true },
                        FromClient::Undone { doc, step, part } => FromPage::Tick { doc, step, part, done: false },
                        FromClient::Expand { doc, step } => FromPage::Expand { doc, step },
                        FromClient::Settings => FromPage::Settings,
                        FromClient::Set(setting) => FromPage::Set(setting),
                        FromClient::Forget { what: Forgets::Speech } => FromPage::ForgetSpeech,
                        // Closed on one page, it closes on all of them; the chat needn't know.
                        FromClient::Hide => {
                            page.send(ToClient::Hide);
                            continue;
                        }
                    };
                    page.to_chat.send(from).ok();
                }
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
    sink.close().await.ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use ukoo_protocol::{Card, Pose, Step};

    #[test]
    fn the_page_speaks_the_engines_protocol() {
        assert!(PAGE.contains(&format!("const PROTOCOL = {VERSION};")), "page.html and protocol::VERSION differ");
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
    fn a_page_opened_while_fren_starts_gets_the_step_under_way() {
        let mut replay = Replay::default();
        replay.keep(&ToClient::Starting { step: Step::Voice, took_ms: 900, left_ms: 12_000 });
        replay.keep(&ToClient::Starting { step: Step::Mind, took_ms: 4_000, left_ms: 9_000 });
        assert_eq!(replay.all(), [r#"{"type":"starting","step":"mind","took_ms":4000,"left_ms":9000}"#], "the latest only");
        replay.keep(&ToClient::Started { took_ms: 13_100 });
        assert!(replay.all().is_empty(), "nothing once Fren has started");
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
