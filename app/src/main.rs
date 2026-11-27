//! Ukoo for Mac: a window on Fren's face page, a menu-bar icon, and `ukoo serve` kept running beside them. Everything
//! Fren does stays in the engine; the page calls the app only to print, which macOS leaves to it.
//!
//! `--page <address>` shows a Fren that's already running, `ukoo talk`'s, instead of starting one. Any other arguments
//! go to `ukoo serve`, such as `--db <a copy of a memory>`.

mod client;
mod engine;

use std::sync::Arc;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::window::Color;
use tauri::{AppHandle, DragDropEvent, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};
#[cfg(target_os = "macos")]
use tauri::{LogicalPosition, TitleBarStyle};
use tokio::sync::{mpsc, watch};
use ukoo_protocol::FromClient;

use crate::engine::Engine;

const MAIN: &str = "main";

const TRAY: &str = "ukoo";
// The menu shows it beside Mute; the window takes it while it has the focus.
const MUTE_KEYS: &str = "Shift+CmdOrCtrl+M";

/// What the app keeps: the page's address as it changes, the menu's line to Fren, whether Fren is muted as its status last
/// said, and the engine when it runs its own.
struct Shell {
    address: watch::Sender<Option<Url>>,
    picks: mpsc::UnboundedSender<FromClient>,
    muted: watch::Receiver<bool>,
    engine: Option<Arc<Engine>>,
}

fn main() {
    let (page, args) = arguments();
    let engine = match page {
        Some(_) => None,
        None => Some(Arc::new(Engine::new(args).expect("the app knows where its own program is"))),
    };
    let (address, following) = watch::channel(page.clone());
    let (picks, picked) = mpsc::unbounded_channel();
    let (muting, muted) = watch::channel(false);
    let shell = Shell { address, picks, muted: muted.clone(), engine };
    let app = tauri::Builder::default()
        .setup(move |app| {
            let (talk, mute) = tray(app.handle())?;
            tauri::async_runtime::spawn(client::follow(following, picked, muting));
            tauri::async_runtime::spawn(show_muted(app.handle().clone(), muted, talk, mute));
            let handle = app.handle().clone();
            match (page, handle.state::<Shell>().engine.clone()) {
                (Some(page), _) => show(&handle, page),
                (None, Some(engine)) => {
                    tauri::async_runtime::spawn(async move { engine.keep_running(|page| show(&handle, page)).await });
                }
                (None, None) => unreachable!("an app with no page to show runs its own Fren"),
            }
            Ok(())
        })
        .manage(shell)
        .on_window_event(|window, event| match event {
            // Closing the window hides it: Fren keeps running, and Open Ukoo brings it back.
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                window.hide().ok();
            }
            // A file dropped on the window goes to the Library, which says why when it can't take one; the page can't see
            // a dropped file's path.
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                for path in paths.iter().filter(|path| path.is_file()) {
                    pick(window.app_handle(), FromClient::Add { path: path.display().to_string() });
                }
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("Ukoo's window and menu start");
    app.run(|app, event| match event {
        // The Dock's icon, clicked: macOS only.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => open(app),
        RunEvent::Exit => {
            if let Some(engine) = &app.state::<Shell>().engine {
                engine.stop();
            }
        }
        _ => {}
    });
}

/// `--page <address>`, and the rest for `ukoo serve`. Launched from the Finder, macOS may add a `-psn_…` of its own.
fn arguments() -> (Option<Url>, Vec<String>) {
    let (mut page, mut rest) = (None, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--page" => page = args.next().and_then(|address| Url::parse(&address).ok()),
            _ if arg.starts_with("-psn_") => {}
            _ => rest.push(arg),
        }
    }
    (page, rest)
}

/// The menu-bar icon and its menu; its Talk and Mute, which follow whether Fren is muted.
fn tray(app: &AppHandle) -> tauri::Result<(MenuItem<tauri::Wry>, MenuItem<tauri::Wry>)> {
    let talk = MenuItem::with_id(app, "talk", "Talk", true, None::<&str>)?;
    let mute = MenuItem::with_id(app, "mute", "Mute", true, Some(MUTE_KEYS))?;
    let menu = Menu::with_items(
        app,
        &[
            &talk,
            &mute,
            &MenuItem::with_id(app, "sleep", "Go to sleep", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "open", "Open Ukoo", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?,
        ],
    )?;
    TrayIconBuilder::with_id(TRAY)
        .icon(tauri::include_image!("icons/tray.png"))
        .icon_as_template(true)
        .tooltip("Ukoo")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "talk" => pick(app, FromClient::Wake),
            "mute" => pick(app, if *app.state::<Shell>().muted.borrow() { FromClient::Unmute } else { FromClient::Mute }),
            "sleep" => pick(app, FromClient::Sleep),
            "open" => open(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok((talk, mute))
}

/// Muted, Mute reads Unmute, Talk waits for it, and the menu-bar icon is struck through, as the window's microphone is.
async fn show_muted(app: AppHandle, mut muted: watch::Receiver<bool>, talk: MenuItem<tauri::Wry>, mute: MenuItem<tauri::Wry>) {
    while muted.changed().await.is_ok() {
        let on = *muted.borrow_and_update();
        mute.set_text(if on { "Unmute" } else { "Mute" }).ok();
        talk.set_enabled(!on).ok();
        let icon = if on { tauri::include_image!("icons/tray-muted.png") } else { tauri::include_image!("icons/tray.png") };
        if let Some(tray) = app.tray_by_id(TRAY) {
            tray.set_icon(Some(icon)).ok();
            tray.set_icon_as_template(true).ok();
        }
    }
}

fn pick(app: &AppHandle, message: FromClient) {
    app.state::<Shell>().picks.send(message).ok();
}

/// Open Ukoo, or the Dock icon: the window comes back, and a Fren that stopped for good starts again.
fn open(app: &AppHandle) {
    if let Some(engine) = &app.state::<Shell>().engine {
        engine.start_if_stopped();
    }
    if let Some(window) = app.get_webview_window(MAIN) {
        window.show().ok();
        window.set_focus().ok();
    }
}

/// The window on the page at `address`: made the first time, and moved to the new address when Fren starts again.
fn show(app: &AppHandle, address: Url) {
    app.state::<Shell>().address.send_replace(Some(address.clone()));
    if let Some(window) = app.get_webview_window(MAIN) {
        window.navigate(address).ok();
        return;
    }
    // The page words its offline line for the app: "serve" when this app runs Fren, "talk" when it shows `ukoo talk`'s.
    let runs = if app.state::<Shell>().engine.is_some() { "serve" } else { "talk" };
    let window = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::External(address))
        .title("Ukoo")
        .inner_size(1180.0, 760.0)
        .min_inner_size(720.0, 520.0);
    // The page runs under macOS's window buttons; Windows keeps its own title bar.
    #[cfg(target_os = "macos")]
    let window = window.title_bar_style(TitleBarStyle::Overlay).hidden_title(true).traffic_light_position(LogicalPosition::new(22.0, 33.0));
    let made = window
        .background_color(Color(5, 5, 5, 255))
        .initialization_script(format!("window.ukooApp = {runs:?};"))
        // The window shows only Fren's page; a link out opens in the browser.
        .on_navigation(|url| own(url) || outside(url))
        .on_new_window(|url, _| {
            outside(&url);
            NewWindowResponse::Deny
        })
        .on_page_load(|_, load| {
            if matches!(load.event(), PageLoadEvent::Finished) {
                eprintln!("Ukoo: the page loaded");
            }
        })
        .build();
    if let Err(e) = made {
        eprintln!("Ukoo: no window: {e}");
    }
}

fn own(url: &Url) -> bool {
    url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
}

/// Opens a web link in the browser; always false, since the window itself never goes there.
fn outside(url: &Url) -> bool {
    if matches!(url.scheme(), "http" | "https") {
        #[cfg(not(windows))]
        std::process::Command::new("/usr/bin/open").arg(url.as_str()).spawn().ok();
        #[cfg(windows)]
        std::process::Command::new("explorer.exe").arg(url.as_str()).spawn().ok();
    }
    false
}
