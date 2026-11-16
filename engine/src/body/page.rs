//! Fren's face in the browser: one page, and a WebSocket that carries the conversation both ways.

use std::mem::discriminant;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use ukoo_protocol::{Face, FromClient, Shows, ToClient, VERSION};

use crate::body::rover::Brake;

pub const ADDRESS: &str = "127.0.0.1:7700";
pub const URL: &str = "http://localhost:7700";
const PAGE: &str = include_str!("page.html");
// The first of the close codes WebSocket leaves to applications: the client speaks another protocol.
const OTHER_PROTOCOL: u16 = 4000;

/// What the page sends: words typed into it, that someone is typing, a press of its wake or stop button, a Mind picked,
/// or the voice's speed or volume set.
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
}

#[derive(Clone)]
pub struct Page {
    events: broadcast::Sender<String>,
    /// What a page opened partway through needs: the conversation so far, then the latest state and status.
    replay: Arc<Mutex<Replay>>,
    /// Stop brakes here, as it's pressed: the chat loop reads the page only between replies.
    brake: Arc<OnceLock<Brake>>,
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
            ToClient::Hello { .. } | ToClient::Pose(_) => {}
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
    /// Serves the page on ADDRESS; what people type into it comes out of the receiver.
    pub async fn serve() -> Result<(Page, mpsc::UnboundedReceiver<FromPage>)> {
        let listener = TcpListener::bind(ADDRESS).await.with_context(|| format!("can't serve the page on {ADDRESS}"))?;
        let (events, _) = broadcast::channel(512);
        let (to_chat, from_page) = mpsc::unbounded_channel();
        let page = Page { events, replay: Arc::new(Mutex::new(Replay::default())), brake: Arc::default() };
        page.send(ToClient::State { state: Face::Idle });
        let serving = page.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(visit(stream, serving.clone(), to_chat.clone()));
            }
        });
        Ok((page, from_page))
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

fn json(event: &ToClient) -> String {
    serde_json::to_string(event).expect("every message has a JSON form")
}

/// One connection from the browser: the page itself, or the WebSocket the page opens back.
async fn visit(mut stream: TcpStream, page: Page, to_chat: mpsc::UnboundedSender<FromPage>) {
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
    // Any website open in the browser could reach localhost, so only this page may listen in or talk.
    #[allow(clippy::result_large_err)] // tungstenite's handshake callback fixes the error type.
    let own_page = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let origin = request.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or("");
        if origin == URL || origin == format!("http://{ADDRESS}") {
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
                        FromClient::Hush => FromPage::Hush { halted: page.brake.get().is_some_and(|brake| brake.stop(Instant::now())) },
                        FromClient::Mind { name } => FromPage::Mind(name),
                        FromClient::Speed { value } => FromPage::Speed(value),
                        FromClient::Volume { value } => FromPage::Volume(value),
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
    use ukoo_protocol::{Card, Pose, Step};

    #[test]
    fn the_page_speaks_the_engines_protocol() {
        assert!(PAGE.contains(&format!("const PROTOCOL = {VERSION};")), "page.html and protocol::VERSION differ");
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
