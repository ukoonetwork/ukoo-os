//! The menu's line to Fren: a socket like the page's, kept open to whichever Fren the window shows, carrying the menu's
//! picks and bringing back whether Fren is muted, or only its microphone off.

use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use tauri::Url;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use ukoo_protocol::{FromClient, ToClient, VERSION};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// As often as the page tries again.
const AGAIN: Duration = Duration::from_millis(1500);

/// What Fren's status last said is off: everything, or only the microphone.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Muting {
    pub muted: bool,
    pub mic_off: bool,
}

/// Follows the page's address as Fren starts and starts again, passing on each pick made while it's connected, and
/// setting `muted` as Fren's status says. Picks made while it isn't connected are dropped, so a Talk can't arrive long
/// after it was asked for.
pub async fn follow(
    mut address: watch::Receiver<Option<Url>>,
    mut picks: mpsc::UnboundedReceiver<FromClient>,
    muted: watch::Sender<Muting>,
) {
    loop {
        let page = address.borrow_and_update().clone();
        if let Some(page) = page
            && let Ok(socket) = connect(&page).await
        {
            pass_on(socket, &mut address, &mut picks, &muted).await;
        }
        let wait = tokio::time::sleep(AGAIN);
        tokio::pin!(wait);
        loop {
            tokio::select! {
                _ = &mut wait => break,
                changed = address.changed() => if changed.is_ok() { break } else { return },
                pick = picks.recv() => if pick.is_none() { return },
            }
        }
    }
}

/// Until the socket closes or Fren moves to another address.
async fn pass_on(
    socket: Socket,
    address: &mut watch::Receiver<Option<Url>>,
    picks: &mut mpsc::UnboundedReceiver<FromClient>,
    muted: &watch::Sender<Muting>,
) {
    let (mut sink, mut source) = socket.split();
    if send(&mut sink, &FromClient::Hello { protocol: VERSION }).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            // All of it is read, so Fren's sending never waits on the menu; only its status is used.
            frame = source.next() => match frame {
                Some(Ok(Frame::Text(text))) => {
                    if let Ok(ToClient::Status { muted: all, mic_off, .. }) = serde_json::from_str(&text) {
                        let now = Muting { muted: all, mic_off };
                        muted.send_if_modified(|was| std::mem::replace(was, now) != now);
                    }
                }
                Some(Ok(_)) => {}
                _ => return,
            },
            pick = picks.recv() => match pick {
                Some(pick) => if send(&mut sink, &pick).await.is_err() { return },
                None => return,
            },
            _ = address.changed() => return,
        }
    }
}

async fn send(sink: &mut SplitSink<Socket, Frame>, message: &FromClient) -> Result<()> {
    let text = serde_json::to_string(message)?;
    Ok(sink.send(Frame::Text(text.into())).await?)
}

/// The page's socket, opened as the page opens it: from its origin, with the token after its address's `#`.
async fn connect(page: &Url) -> Result<Socket> {
    let host = page.host_str().context("no host")?;
    let port = page.port().context("no port")?;
    let mut socket = format!("ws://{host}:{port}/talk");
    if let Some(token) = page.fragment().and_then(|fragment| fragment.strip_prefix("token=")) {
        socket.push_str(&format!("?token={token}"));
    }
    let mut request = socket.into_client_request()?;
    request.headers_mut().insert("Origin", HeaderValue::from_str(&format!("http://{host}:{port}"))?);
    Ok(tokio_tungstenite::connect_async(request).await?.0)
}
