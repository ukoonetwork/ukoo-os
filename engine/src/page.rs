//! Pebble's face in the browser: one page, and a WebSocket that carries the conversation both ways.

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;

pub const ADDRESS: &str = "127.0.0.1:7700";
pub const URL: &str = "http://localhost:7700";
const PAGE: &str = include_str!("page.html");

/// What the page sends: words typed into it, that someone is typing, or a press of its wake or stop button.
pub enum FromPage {
    Said(String),
    Typing,
    Wake,
    Hush,
}

#[derive(Clone)]
pub struct Page {
    events: broadcast::Sender<String>,
    /// What a page opened partway through needs: the conversation so far, then the latest state and status.
    replay: Arc<Mutex<Replay>>,
}

#[derive(Default)]
struct Replay {
    log: Vec<Value>,
    latest: Vec<(String, String)>,
}

// Enough of the conversation and the activity to fill the page after a reload.
const REPLAYED: usize = 300;

impl Replay {
    fn keep(&mut self, event: &Value, text: &str) {
        let kind = event["type"].as_str().unwrap_or("");
        match kind {
            // What's on show stays until it's closed, so a page opened later shows it too.
            "hide" => self.latest.retain(|(k, _)| k != "show"),
            "state" | "status" | "timing" | "show" => {
                self.latest.retain(|(k, _)| k != kind);
                self.latest.push((kind.to_string(), text.to_string()));
            }
            "pebble" => match self.log.last_mut() {
                Some(open) if open["type"] == "pebble" => {
                    let piece = format!("{}{}", open["piece"].as_str().unwrap_or(""), event["piece"].as_str().unwrap_or(""));
                    open["piece"] = Value::String(piece);
                }
                _ => self.log.push(event.clone()),
            },
            "you" | "pebble_end" | "note" => self.log.push(event.clone()),
            _ => {}
        }
        if self.log.len() > REPLAYED {
            self.log.drain(..self.log.len() - REPLAYED);
        }
    }

    fn all(&self) -> Vec<String> {
        let mut all: Vec<String> = self.log.iter().map(Value::to_string).collect();
        all.extend(self.latest.iter().map(|(_, text)| text.clone()));
        all
    }
}

impl Page {
    /// Serves the page on ADDRESS; what people type into it comes out of the receiver.
    pub async fn serve() -> Result<(Page, mpsc::UnboundedReceiver<FromPage>)> {
        let listener = TcpListener::bind(ADDRESS).await.with_context(|| format!("can't serve the page on {ADDRESS}"))?;
        let (events, _) = broadcast::channel(512);
        let (to_chat, from_page) = mpsc::unbounded_channel();
        let page = Page { events, replay: Arc::new(Mutex::new(Replay::default())) };
        page.send(json!({ "type": "state", "state": "idle" }));
        let serving = page.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(visit(stream, serving.clone(), to_chat.clone()));
            }
        });
        Ok((page, from_page))
    }

    /// Whether any browser has the page open.
    pub fn watched(&self) -> bool {
        self.events.receiver_count() > 0
    }

    pub fn send(&self, event: Value) {
        let text = event.to_string();
        self.replay.lock().unwrap().keep(&event, &text);
        self.events.send(text).ok();
    }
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
    let own_page = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let origin = request.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or("");
        if origin == URL || origin == format!("http://{ADDRESS}") {
            Ok(response)
        } else {
            let mut refused = ErrorResponse::new(Some("only Pebble's own page can connect".into()));
            *refused.status_mut() = StatusCode::FORBIDDEN;
            Err(refused)
        }
    };
    let Ok(socket) = tokio_tungstenite::accept_hdr_async(stream, own_page).await else { return };
    let (mut sink, mut source) = socket.split();
    let mut events = page.events.subscribe();
    let replay = page.replay.lock().unwrap().all();
    for event in replay {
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
                    let Ok(message) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                    let from = match (message["type"].as_str(), message["text"].as_str()) {
                        (Some("say"), Some(said)) => FromPage::Said(said.to_string()),
                        (Some("typing"), _) => FromPage::Typing,
                        (Some("wake"), _) => FromPage::Wake,
                        (Some("hush"), _) => FromPage::Hush,
                        // Closed on one page, it closes on all of them; the chat needn't know.
                        (Some("hide"), _) => {
                            page.send(json!({ "type": "hide" }));
                            continue;
                        }
                        _ => continue,
                    };
                    to_chat.send(from).ok();
                }
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
}
