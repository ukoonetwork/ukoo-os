// On Windows Ukoo is a window, not a console program, so no empty console opens beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Ukoo's app: a window on Fren's face page, a menu-bar icon, and `ukoo serve` kept running beside them. Everything
//! Fren does stays in the engine; the page calls the app only to print, which macOS leaves to it, to uninstall Ukoo,
//! which takes the app too, to forget or export the memory, which needs Fren stopped, and to export the logs.
//!
//! `--page <address>` shows a Fren that's already running, `ukoo talk`'s, instead of starting one. `--home <folder>`
//! keeps everything in `<folder>/.ukoo`, so a second Ukoo starts as a new person's would:
//! `open -n -a Ukoo --args --home ~/ukoo-fresh`. Any other arguments go to `ukoo serve`, such as `--db <a copy of a memory>`.

mod account;
mod client;
mod engine;
mod home;
#[cfg(target_os = "linux")]
mod linux;
mod logs;
mod memory;
#[cfg(target_os = "macos")]
mod place;
mod uninstall;
mod update;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::window::Color;
use tauri::{
    AppHandle, DragDropEvent, Manager, RunEvent, Url, UserAttentionType, Webview, WebviewUrl, WebviewWindowBuilder, WindowEvent, Wry,
};
#[cfg(target_os = "macos")]
use tauri::{LogicalPosition, TitleBarStyle};
use tokio::sync::{mpsc, watch};
use ukoo_protocol::FromClient;

use crate::client::Muting;
use crate::engine::{Engine, News};

const MAIN: &str = "main";

const TRAY: &str = "ukoo";
// The menu shows it beside Mute; the window takes it while it has the focus.
const MUTE_KEYS: &str = "Shift+CmdOrCtrl+M";
const OPEN: &str = "Open Ukoo";

/// What the app keeps: the page's address as it changes, the menu's line to Fren, what's muted as its status last said,
/// the engine when it runs its own, and how far Settings' Uninstall has got.
struct Shell {
    address: watch::Sender<Option<Url>>,
    picks: mpsc::UnboundedSender<FromClient>,
    muted: watch::Receiver<Muting>,
    engine: Option<Arc<Engine>>,
    uninstalling: AtomicBool,
    /// All but the app is gone, and it goes once it quits.
    uninstalled: AtomicBool,
    /// How the last Forget everything or Export went, until the page asks.
    done: Mutex<Option<memory::Done>>,
}

impl Shell {
    /// Whether `webview` shows the page of the Fren running now: no other page may stop it.
    fn shows_its_page(&self, webview: &Webview) -> bool {
        let Ok(asking) = webview.url() else { return false };
        self.address.borrow().as_ref().is_some_and(|page| page.origin() == asking.origin())
    }
}

/// The menu's items that follow what's muted, and Open Ukoo, which says how far setup is while it runs.
struct Items {
    talk: MenuItem<tauri::Wry>,
    mute: MenuItem<tauri::Wry>,
    mic: MenuItem<tauri::Wry>,
    open: MenuItem<tauri::Wry>,
}

fn main() {
    #[cfg(target_os = "linux")]
    linux::before_window();
    let (page, args) = arguments();
    // Held until the app quits; an app showing `ukoo talk`'s page runs no Fren, so it needs none.
    let _folder = match page {
        Some(_) => None,
        None => {
            home::ignore_wakes();
            match home::hold() {
                home::Held::Ours(lock) => Some(lock),
                home::Held::Theirs(pid) => {
                    home::wake(pid);
                    return;
                }
                home::Held::Unknown => None,
            }
        }
    };
    let engine = match page {
        Some(_) => None,
        None => Some(Arc::new(Engine::new(args).expect("the app knows where its own program is"))),
    };
    let (address, following) = watch::channel(page.clone());
    let (picks, picked) = mpsc::unbounded_channel();
    let (muting, muted) = watch::channel(Muting::default());
    let shell = Shell {
        address,
        picks,
        muted: muted.clone(),
        engine,
        uninstalling: AtomicBool::new(false),
        uninstalled: AtomicBool::new(false),
        done: Mutex::new(None),
    };
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            uninstall::uninstall,
            memory::forget_everything,
            memory::export_memory,
            memory::memory_done,
            logs::export_logs,
            update::update,
            update::download_update,
            update::restart_to_update,
            update::set_update_auto,
            update::check_update,
            update::install_update,
            update::set_update_daily,
            account::account,
            account::send_code,
            account::check_code,
            account::sign_out
        ])
        .setup(move |app| {
            if update::put_in_waiting(app.handle()) {
                return Ok(());
            }
            let (menu, items) = tray(app.handle())?;
            let open_item = items.open.clone();
            tauri::async_runtime::spawn(update::watch(app.handle().clone(), menu));
            // Builds on this Mac stay out of the counts unless pointed at a server to try.
            if !cfg!(debug_assertions) || std::env::var_os("UKOO_ACCOUNTS").is_some() {
                tauri::async_runtime::spawn(account::beats(app.handle().clone()));
            }
            tauri::async_runtime::spawn(client::follow(following, picked, muting));
            tauri::async_runtime::spawn(show_muted(app.handle().clone(), muted, items));
            let woken = app.handle().clone();
            tauri::async_runtime::spawn(async move { home::woken(|| open(&woken)).await });
            #[cfg(target_os = "linux")]
            tauri::async_runtime::spawn(linux::quit_when_told(app.handle().clone()));
            let handle = app.handle().clone();
            if let Some(engine) = &handle.state::<Shell>().engine {
                engine.set_looks(update::daily(&handle));
            }
            match (page, handle.state::<Shell>().engine.clone()) {
                (Some(page), _) => show(&handle, page),
                (None, Some(engine)) => {
                    tauri::async_runtime::spawn(async move { engine.keep_running(|news| told(&handle, &open_item, news)).await });
                }
                (None, None) => unreachable!("an app with no page to show runs its own Fren"),
            }
            Ok(())
        })
        .manage(shell)
        .manage(update::Updates::default())
        .manage(account::Account::default())
        .on_window_event(|window, event| match event {
            // Closing the window hides it: Fren keeps running, and Open Ukoo brings it back. Once Ukoo is uninstalled it
            // quits, and the app goes after it; so it does where no tray icon would show that Fren still listens.
            WindowEvent::CloseRequested { api, .. } => {
                if window.app_handle().state::<Shell>().uninstalled.load(Ordering::SeqCst) || !has_tray() {
                    window.app_handle().exit(0);
                } else {
                    api.prevent_close();
                    window.hide().ok();
                }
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
            "--home" => {
                if let Some(home) = args.next() {
                    // Before any thread starts, so nothing reads the environment while it changes; every ukoo the app
                    // runs, and its logs, follow it.
                    unsafe { std::env::set_var("UKOO_HOME", home) };
                }
            }
            _ if arg.starts_with("-psn_") => {}
            _ => rest.push(arg),
        }
    }
    (page, rest)
}

/// The menu-bar icon and its menu, which an update adds to; its Talk, Mute and microphone, which follow what's muted.
fn tray(app: &AppHandle) -> tauri::Result<(Menu<Wry>, Items)> {
    let talk = MenuItem::with_id(app, "talk", "Talk", true, None::<&str>)?;
    let mute = MenuItem::with_id(app, "mute", "Mute", true, Some(MUTE_KEYS))?;
    let mic = MenuItem::with_id(app, "mic", "Turn off microphone", true, None::<&str>)?;
    let open_item = MenuItem::with_id(app, "open", OPEN, true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &talk,
            &mute,
            &mic,
            &MenuItem::with_id(app, "sleep", "Go to sleep", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &open_item,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?,
        ],
    )?;
    TrayIconBuilder::with_id(TRAY)
        .icon(tray_icon(false))
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip("Ukoo")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "talk" => pick(app, FromClient::Wake),
            "mute" => pick(app, if app.state::<Shell>().muted.borrow().muted { FromClient::Unmute } else { FromClient::Mute }),
            "mic" => pick(app, FromClient::Mic { on: app.state::<Shell>().muted.borrow().mic_off }),
            "sleep" => pick(app, FromClient::Sleep),
            "open" => open(app),
            update::RESTART => update::restart(app),
            update::DOWNLOAD => update::download(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok((menu, Items { talk, mute, mic, open: open_item }))
}

/// Whether an icon in the menu bar or the tray says Ukoo runs while its window is closed.
fn has_tray() -> bool {
    #[cfg(target_os = "linux")]
    return linux::has_tray();
    #[cfg(not(target_os = "linux"))]
    true
}

/// The menu-bar icon: the Mac tints its black one to the bar, while Windows and Linux draw an icon as it is, so there
/// it's bone with a dark edge, seen on a dark or a light taskbar.
fn tray_icon(muted: bool) -> tauri::image::Image<'static> {
    match (!cfg!(target_os = "macos"), muted) {
        (false, false) => tauri::include_image!("icons/tray.png"),
        (false, true) => tauri::include_image!("icons/tray-muted.png"),
        (true, false) => tauri::include_image!("icons/tray-windows.png"),
        (true, true) => tauri::include_image!("icons/tray-muted-windows.png"),
    }
}

/// Muted, Mute reads Unmute, Talk and the microphone wait for it, and the menu-bar icon is struck through, as the window's
/// microphone is. With only the microphone off, Talk turns it on.
async fn show_muted(app: AppHandle, mut muted: watch::Receiver<Muting>, items: Items) {
    while muted.changed().await.is_ok() {
        let now = *muted.borrow_and_update();
        items.mute.set_text(if now.muted { "Unmute" } else { "Mute" }).ok();
        items.talk.set_enabled(!now.muted).ok();
        items.mic.set_text(if now.mic_off { "Turn on microphone" } else { "Turn off microphone" }).ok();
        items.mic.set_enabled(!now.muted).ok();
        if let Some(tray) = app.tray_by_id(TRAY) {
            tray.set_icon(Some(tray_icon(now.muted))).ok();
            tray.set_icon_as_template(cfg!(target_os = "macos")).ok();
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
        eprintln!("Ukoo: the window comes up");
        window.show().ok();
        window.set_focus().ok();
    }
}

/// What the engine's keeper says, done here: a page to show, how far setup is in the menu bar, and once setup is through
/// the window back, if it was closed, with the Dock's icon bouncing for it.
fn told(app: &AppHandle, open_item: &MenuItem<Wry>, news: News) {
    match news {
        News::Page(address) => show(app, address),
        News::Downloaded(percent) => drop(open_item.set_text(format!("Open Ukoo · getting Fren ready, {percent}%"))),
        News::SetUp => {
            open_item.set_text(OPEN).ok();
            if let Some(window) = app.get_webview_window(MAIN) {
                if !window.is_visible().unwrap_or(true) {
                    window.request_user_attention(Some(UserAttentionType::Informational)).ok();
                }
                window.show().ok();
                window.set_focus().ok();
            }
        }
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
        .initialization_script(format!("window.ukooApp = {runs:?}; window.ukooTray = {};", has_tray()))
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
        #[cfg(target_os = "macos")]
        std::process::Command::new("/usr/bin/open").arg(url.as_str()).spawn().ok();
        #[cfg(target_os = "linux")]
        linux::open(url.as_str()).ok();
        #[cfg(windows)]
        open_link(url.as_str());
    }
    false
}

/// Opens `link` in the default browser through the shell, as a click would: Explorer reads commas in an address as its
/// own switches.
#[cfg(windows)]
fn open_link(link: &str) {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(window: isize, verb: *const u16, file: *const u16, parameters: *const u16, folder: *const u16, show: i32)
        -> isize;
    }
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file) = (wide("open"), wide(link));
    // Off the window's thread, since the shell may take a moment to find the browser.
    std::thread::spawn(move || {
        // SAFETY: both strings are NUL-ended UTF-16 that outlive the call; the rest may be null. 1 is SW_SHOWNORMAL.
        unsafe { ShellExecuteW(0, verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
    });
}

#[cfg(test)]
mod tests {
    // A call the page makes without its permission is refused, and the page can't tell that from any other failure.
    #[test]
    fn every_call_the_page_makes_is_allowed() {
        let page = include_str!("../../engine/src/body/page.html");
        let allowed = include_str!("../capabilities/main.json");
        let made: std::collections::BTreeSet<&str> = page.split("invoke(\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
        assert!(made.len() > 10, "the page's calls are found: {made:?}");
        for call in made {
            let permission = match call.strip_prefix("plugin:") {
                Some(plugin) => format!("\"core:{}\"", plugin.replace('|', ":allow-")),
                None => format!("\"allow-{}\"", call.replace('_', "-")),
            };
            assert!(allowed.contains(&permission), "the page calls {call} but capabilities/main.json doesn't allow it");
        }
    }
}
