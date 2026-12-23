//! Muse Browser — a Chromium-based browser written in Rust.
//!
//! The rendering engine is WebView2 (Microsoft Edge / Chromium), which
//! ships with Windows 11, driven through the `wry` crate. The window and
//! event loop come from `tao`. The tab strip / toolbar ("chrome") is an
//! embedded HTML page in its own child webview, talking to Rust over IPC;
//! each tab is another child webview below it.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod ext;
mod security;
mod update;
use security::{is_public_http_url, make_token, percent_encode, redact_urls, resolve_redirect};
mod ui;

use std::path::{Path, PathBuf};

use muse_browser_core as core;
use serde::{Deserialize, Serialize};
use tao::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Fullscreen, Window, WindowBuilder},
};
use wry::{NewWindowResponse, PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder};
#[cfg(windows)]
use wry::{WebViewBuilderExtWindows, WebViewExtWindows};

/// Slot holding the spare webview handed to WebView2 when a page opens
/// a new window, so the engine itself navigates it and form POSTs
/// (target=_blank) keep their method and body instead of becoming GETs.
#[cfg(windows)]
type SpareSlot = std::sync::Arc<
    std::sync::Mutex<
        Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2>,
    >,
>;

const CHROME_HEIGHT: f64 = 90.0; // tab strip (42) + toolbar (48), logical px
const FAVBAR_HEIGHT: f64 = 34.0;
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
enum UserEvent {
    Chrome(String),
    Content { tab: u64, message: String },
    SourceChanged { tab: u64, url: String },
    PushState,
    OpenUrl(String),
    Title { tab: u64, title: String },
    PageLoad { tab: u64, finished: bool, url: String },
    NewWindow(String),
    NewWindowAdopted(String),
    ChromeReady,
    Fullscreen { tab: u64, on: bool },
    Toast(String),
    DownloadStarted {
        name: String,
    },
    DownloadCompleted {
        url: String,
        path: Option<PathBuf>,
        success: bool,
    },
    ExtensionLoaded {
        name: String,
        success: bool,
        detail: String,
    },
    DownloadProgress {
        name: String,
        received: i64,
        total: i64,
    },
    ExtensionFileReady(PathBuf),
    DownloadAborted(PathBuf),
    FallbackDownload(String),
    ExtensionDownloadFailed(String),
    SuspendCheck,
    Suspended { tab: u64, ok: bool },
    UpdateStatus(String),
    UpdateReady { version: String, path: PathBuf },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    title: String,
    url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    favorites: Vec<Entry>,
    #[serde(default)]
    history: Vec<Entry>,
    #[serde(default = "default_true")]
    bookmarks_bar: bool,
    #[serde(default = "default_true")]
    restore_tabs: bool,
    #[serde(default = "default_search_engine")]
    search_engine: String,
    #[serde(default)]
    downloads: Vec<DownloadRecord>,
    #[serde(default = "default_true")]
    compact: bool,
    #[serde(default)]
    session: Vec<String>,
    #[serde(default)]
    session_active: usize,
    #[serde(default)]
    session_pinned: Vec<bool>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            favorites: Vec::new(),
            history: Vec::new(),
            bookmarks_bar: true,
            restore_tabs: true,
            search_engine: default_search_engine(),
            downloads: Vec::new(),
            compact: true,
            session: Vec::new(),
            session_active: 0,
            session_pinned: Vec::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_search_engine() -> String {
    "google".to_string()
}

#[derive(Debug, Clone, Serialize)]
struct DownloadInfo {
    name: String,
    received: i64,
    total: i64,
    done: bool,
    path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DownloadRecord {
    name: String,
    path: String,
}

#[derive(Clone, Copy)]
enum NavAction {
    Back,
    Forward,
    Reload,
}

struct Tab {
    id: u64,
    origin: std::sync::Arc<std::sync::Mutex<String>>,
    token: String,
    webview: WebView,
    title: String,
    url: String,
    loading: bool,
    zoom: f64,
    pinned: bool,
    muted: bool,
    pending_url: Option<String>,
    hidden_since: Option<std::time::Instant>,
    suspended: bool,
}

struct Browser {
    window: Window,
    context: WebContext,
    chrome: WebView,
    proxy: EventLoopProxy<UserEvent>,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    panel_height: f64,
    toast_height: f64,
    downloads_height: f64,
    downloads: Vec<DownloadInfo>,
    incognito: bool,
    read_only_store: bool,
    pending_extension: Option<(PathBuf, ext::ExtensionPreview, &'static str)>,
    last_state_json: std::cell::RefCell<String>,
    last_state_sig: std::cell::RefCell<u64>,
    sent_slice_sigs: std::cell::RefCell<[u64; 4]>,
    pending_slice_sigs: std::cell::RefCell<[u64; 4]>,
    last_layout: std::cell::RefCell<Option<(u32, u32, u32, u64, usize)>>,
    last_push: std::cell::RefCell<Option<std::time::Instant>>,
    last_store_json: std::cell::RefCell<String>,
    fullscreen: bool,
    fullscreen_by_user: bool,
    restoring: bool,
    suppress_session: bool,
    push_pending: std::sync::Arc<std::sync::atomic::AtomicBool>,
    chrome_revealed: bool,
    store: Store,
    store_path: PathBuf,
    store_tx: std::sync::mpsc::Sender<(PathBuf, String, Option<std::sync::mpsc::Sender<()>>)>,
    extensions_dir: PathBuf,
    extensions: Vec<ext::InstalledExtension>,
    spare: Option<Tab>,
    #[cfg(windows)]
    spare_slot: SpareSlot,
    closed_urls: Vec<String>,
    close_requested: bool,
    close_reason: String,
    update_status: String,
    update_ready: Option<(String, PathBuf)>,
}

pub(crate) fn app_data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("MuseBrowser");
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("MuseBrowser-data")))
        .unwrap_or_else(|| PathBuf::from("MuseBrowser-data"))
}


/// Schemes only the browser itself may navigate to.
fn is_privileged(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["file://", "view-source:", "chrome-extension://", "edge://", "data:text/html"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

impl Browser {
    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn tab_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn set_fullscreen(&mut self, on: bool) {
        if self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        self.chrome_revealed = false;
        self.window.set_fullscreen(if on {
            Some(Fullscreen::Borderless(None))
        } else {
            None
        });
        self.layout();
        if let Some(tab) = self.active_tab() {
            let _ = tab.webview.focus();
        }
    }

    fn layout(&self) {
        let size = self.window.inner_size();
        let scale = self.window.scale_factor();
        let chrome_h = if self.fullscreen && !self.chrome_revealed {
            0
        } else {
            (((if self.store.compact { 48.0 } else { CHROME_HEIGHT }
                + if self.store.bookmarks_bar { FAVBAR_HEIGHT } else { 0.0 }
                + self.panel_height
                + self.toast_height
                + self.downloads_height)
                * scale)
                .round() as u32)
                .min(size.height)
        };
        // Resize drags fire this in bursts; identical geometry is a no-op.
        let layout_key = (size.width, size.height, chrome_h,
            self.active_tab().map(|t| t.id).unwrap_or(0), self.tabs.len());
        if *self.last_layout.borrow() == Some(layout_key) {
            return;
        }
        *self.last_layout.borrow_mut() = Some(layout_key);
        let _ = self.chrome.set_visible(!self.fullscreen || self.chrome_revealed);
        let _ = self.chrome.set_bounds(Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(size.width, chrome_h).into(),
        });
        // Only the visible tab is resized; the others get their
        // bounds when activated (no relayout of hidden pages).
        for (i, tab) in self.tabs.iter().enumerate() {
            if i != self.active {
                let _ = tab.webview.set_visible(false);
                continue;
            }
            let _ = tab.webview.set_bounds(Rect {
                position: PhysicalPosition::new(0, chrome_h as i32).into(),
                size: PhysicalSize::new(size.width, size.height.saturating_sub(chrome_h)).into(),
            });
            let _ = tab.webview.set_visible(true);
        }
        if let Some(spare) = &self.spare {
            let _ = spare.webview.set_bounds(Rect {
                position: PhysicalPosition::new(0, chrome_h as i32).into(),
                size: PhysicalSize::new(size.width, size.height.saturating_sub(chrome_h)).into(),
            });
            let _ = spare.webview.set_visible(false);
        }
    }

    fn push_state(&self) {
        // Throttle BEFORE serializing: bursts of title/URL/download
        // events must not rebuild the whole state JSON each time.
        let now = std::time::Instant::now();
        let throttled = self
            .last_push
            .borrow()
            .map(|t| now.duration_since(t).as_millis() < 120)
            .unwrap_or(false);
        if throttled {
            // One deferred push per burst, not one thread per event.
            if !self
                .push_pending
                .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let proxy = self.proxy.clone();
                let pending = self.push_pending.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                    pending.store(false, std::sync::atomic::Ordering::SeqCst);
                    let _ = proxy.send_event(UserEvent::PushState);
                });
            }
            return;
        }
        // Cheap signature first: hashing the fields is far cheaper
        // than serializing the whole state (history etc. +
        // history) and evaluating it in the chrome on every event.
        {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};
            let mut h = DefaultHasher::new();
            for (i, t) in self.tabs.iter().enumerate() {
                t.id.hash(&mut h); t.title.hash(&mut h); t.url.hash(&mut h);
                t.loading.hash(&mut h); (i == self.active).hash(&mut h);
                t.pinned.hash(&mut h); t.muted.hash(&mut h);
            }
            let mut slice_sigs = [0u64; 4];
            {
                let mut fh = DefaultHasher::new();
                for f in &self.store.favorites { f.title.hash(&mut fh); f.url.hash(&mut fh); }
                slice_sigs[0] = fh.finish(); slice_sigs[0].hash(&mut h);
                let mut hh = DefaultHasher::new();
                for e in self.store.history.iter().take(60) { e.title.hash(&mut hh); e.url.hash(&mut hh); }
                slice_sigs[1] = hh.finish(); slice_sigs[1].hash(&mut h);
                let mut dh = DefaultHasher::new();
                for d in &self.downloads {
                    d.name.hash(&mut dh); d.received.hash(&mut dh);
                    d.total.hash(&mut dh); d.done.hash(&mut dh); d.path.hash(&mut dh);
                }
                slice_sigs[2] = dh.finish(); slice_sigs[2].hash(&mut h);
                let mut eh = DefaultHasher::new();
                for e in &self.extensions { e.id.hash(&mut eh); e.name.hash(&mut eh); }
                slice_sigs[3] = eh.finish(); slice_sigs[3].hash(&mut h);
            }
            *self.pending_slice_sigs.borrow_mut() = slice_sigs;
            self.store.bookmarks_bar.hash(&mut h);
            self.store.restore_tabs.hash(&mut h);
            self.store.compact.hash(&mut h);
            self.store.search_engine.hash(&mut h);
            self.incognito.hash(&mut h);
            self.update_status.hash(&mut h);
            self.update_ready.as_ref().map(|(v, _)| v).hash(&mut h);
            if let Some(t) = self.active_tab() { t.zoom.to_bits().hash(&mut h); }
            if let Some((_, preview, origin)) = &self.pending_extension {
                preview.name.hash(&mut h); preview.version.hash(&mut h);
                preview.permissions.hash(&mut h); origin.hash(&mut h);
            }
            let sig = h.finish();
            *self.last_push.borrow_mut() = Some(now);
            if sig == *self.last_state_sig.borrow() && !self.last_state_json.borrow().is_empty() {
                // Nothing visible changed; still keep the window
                // title in sync below.
                if let Some(t) = self.active_tab() {
                    if t.url == core::HOME_URL || t.title.is_empty() {
                        self.window.set_title("Muse Browser");
                    } else {
                        self.window.set_title(&format!("{} \u{2014} Muse Browser", t.title));
                    }
                }
                return;
            }
            *self.last_state_sig.borrow_mut() = sig;
        }
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let host = core::host_of(&t.url);
                serde_json::json!({
                    "id": t.id,
                    "title": t.title,
                    "url": t.url,
                    "host": host,
                    "loading": t.loading,
                    "active": i == self.active,
                    "pinned": t.pinned,
                    "muted": t.muted,
                })
            })
            .collect();
        let (address, secure, is_favorite, zoom) = match self.active_tab() {
            Some(t) => (
                core::display_address(&t.url),
                core::is_secure(&t.url),
                self.store.favorites.iter().any(|f| f.url == t.url),
                t.zoom,
            ),
            None => (String::new(), false, false, 1.0),
        };
        // Heavy slices (favorites/history/downloads/extensions) are
        // only sent when they changed; chrome merges partial updates,
        // so navigation events no longer re-serialize/re-parse them.
        let force_all = self.last_state_json.borrow().is_empty();
        let pending = *self.pending_slice_sigs.borrow();
        let sent = *self.sent_slice_sigs.borrow();
        let mut state = serde_json::json!({
            "tabs": tabs,
            "address": address,
            "secure": secure,
            "isFavorite": is_favorite,
            "zoom": zoom,
            "bookmarksBar": self.store.bookmarks_bar,
            "restoreTabs": self.store.restore_tabs,
            "incognito": self.incognito,
            "compact": self.store.compact,
            "pendingExtension": self.pending_extension.as_ref().map(|(_, preview, origin)| {
                serde_json::json!({
                    "name": preview.name,
                    "version": preview.version,
                    "permissions": preview.permissions,
                    "origin": origin,
                })
            }),
            "searchEngine": self.store.search_engine,
            "version": VERSION,
            "updateStatus": self.update_status,
            "updateReadyVersion": self.update_ready.as_ref().map(|(v, _)| v.clone()),
        });
        if force_all || pending[0] != sent[0] {
            state["favorites"] = serde_json::json!(self.store.favorites);
        }
        if force_all || pending[1] != sent[1] {
            state["history"] =
                serde_json::json!(self.store.history.iter().take(60).collect::<Vec<_>>());
        }
        if force_all || pending[2] != sent[2] {
            state["downloads"] = serde_json::json!(self.downloads);
        }
        if force_all || pending[3] != sent[3] {
            state["extensions"] = serde_json::json!(self.extensions);
        }
        *self.sent_slice_sigs.borrow_mut() = pending;
        // SPA URL reports and title changes fire this in bursts;
        // re-rendering the chrome (glass blur) for identical state
        // is what made page loads feel stuck.
        let state_text = state.to_string();
        *self.last_push.borrow_mut() = Some(now);
        if *self.last_state_json.borrow() != state_text {
            // Reuse the serialized text instead of serializing twice.
            let _ = self
                .chrome
                .evaluate_script(&format!("window.__update && window.__update({state_text})"));
            *self.last_state_json.borrow_mut() = state_text;
        }
        if let Some(t) = self.active_tab() {
            if t.url == core::HOME_URL || t.title.is_empty() {
                self.window.set_title("Muse Browser");
            } else {
                self.window.set_title(&format!("{} — Muse Browser", t.title));
            }
        }
    }

    fn save_store(&self) {
        if self.incognito || self.read_only_store || self.restoring {
            return;
        }
        // Persist the open tabs as the session to restore next launch
        // (crash-safe: saved on every tab/navigation change, not only
        // on a clean close).
        let mut store = self.store.clone();
        if self.suppress_session {
            // Just cleared browsing data: keep the saved session
            // empty until the user navigates somewhere new.
            store.session = Vec::new();
            store.session_pinned = Vec::new();
            store.session_active = 0;
        } else if !self.tabs.is_empty() {
            let saved: Vec<&Tab> = self
                .tabs
                .iter()
                .filter(|t| t.url != "about:blank")
                .collect();
            store.session = saved.iter().map(|t| t.url.clone()).collect();
            store.session_pinned = saved.iter().map(|t| t.pinned).collect();
            // Index within the filtered (non-blank) session list.
            store.session_active = self.tabs[..=self.active.min(self.tabs.len() - 1)]
                .iter()
                .filter(|t| t.url != "about:blank")
                .count()
                .saturating_sub(1)
                .min(store.session.len().saturating_sub(1));
        }
        if let Ok(json) = serde_json::to_string(&store) {
            // Navigation fires this constantly; skip the disk write
            // when nothing actually changed.
            if *self.last_store_json.borrow() == json {
                return;
            }
            *self.last_store_json.borrow_mut() = json.clone();
            // Serialized writer thread: writes can never land out
            // of order, and the main thread never waits on disk.
            let _ = self.store_tx.send((self.store_path.clone(), json, None));
        }
    }

    fn record_history(&mut self, title: &str, url: &str) {
        if self.incognito {
            return;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        if self.store.history.first().map(|e| e.url.as_str()) == Some(url) {
            if !title.is_empty() {
                self.store.history[0].title = title.to_string();
                self.save_store();
            }
            return;
        }
        self.store.history.insert(
            0,
            Entry {
                title: if title.is_empty() {
                    core::host_of(url)
                } else {
                    title.to_string()
                },
                url: url.to_string(),
            },
        );
        self.store.history.truncate(300);
        self.save_store();
    }

    fn build_tab(&mut self, url: &str) -> Result<Tab, wry::Error> {
        let id = self.next_id;
        self.next_id += 1;
        let token = make_token(id);
        // Privileged initial URLs (edge:// passwords, file:// from
        // the menu) start trusted via the HOME sentinel; the first
        // SourceChanged replaces it with the real URL.
        let privileged = is_privileged(url);
        let origin = std::sync::Arc::new(std::sync::Mutex::new(
            if privileged { core::HOME_URL.to_string() } else { url.to_string() },
        ));
        let origin_nav = origin.clone();
        let proxy = self.proxy.clone();
        let proxy_title = self.proxy.clone();
        let proxy_load = self.proxy.clone();
        let proxy_window = self.proxy.clone();
        #[cfg(windows)]
        let spare_slot = self.spare_slot.clone();
        let proxy_download = self.proxy.clone();
        let proxy_download_started = self.proxy.clone();
        let downloads_dir = self.extensions_dir.with_file_name("ExtensoesDownloads");
        let user_downloads = user_downloads_dir();

        let mut builder = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_bounds(Rect::default())
            .with_visible(false)
            .with_devtools(true)
            .with_hotkeys_zoom(true)
            .with_clipboard(true)
            .with_back_forward_navigation_gestures(true)
            .with_initialization_script(ui::content_init_script(&token))
            .with_ipc_handler(move |request| {
                let _ = proxy.send_event(UserEvent::Content {
                    tab: id,
                    message: request.body().clone(),
                });
            })
            .with_document_title_changed_handler(move |title| {
                let _ = proxy_title.send_event(UserEvent::Title { tab: id, title });
            })
            .with_on_page_load_handler(move |event, url| {
                let _ = proxy_load.send_event(UserEvent::PageLoad {
                    tab: id,
                    finished: matches!(event, PageLoadEvent::Finished),
                    url,
                });
            })
            .with_new_window_req_handler(move |url, _features| {
                // Web content may only open web windows: no file://,
                // edge:// or external-app schemes via window.open.
                let lower = url.to_ascii_lowercase();
                if !["https://", "http://", "about:"]
                    .iter()
                    .any(|scheme| lower.starts_with(scheme))
                {
                    return NewWindowResponse::Deny;
                }
                // Hand WebView2 our spare webview so it performs the
                // navigation itself: window.open and form POSTs to a
                // new window keep their method/body (a plain new tab
                // opened by URL would turn the POST into a GET).
                #[cfg(windows)]
                {
                    if let Ok(mut guard) = spare_slot.lock() {
                        if let Some(webview) = guard.take() {
                            let _ = proxy_window
                                .send_event(UserEvent::NewWindowAdopted(url));
                            return NewWindowResponse::Create { webview };
                        }
                    }
                }
                let _ = proxy_window.send_event(UserEvent::NewWindow(url));
                NewWindowResponse::Deny
            })
            .with_download_started_handler(move |url, path| {
                // Always give the engine an explicit destination:
                // without one it interrupts the download.
                if core::is_chrome_store_crx_url(&url) {
                    // Chrome Web Store installs arrive as a .crx
                    // download: save it where the completion handler
                    // can install it.
                    let _ = std::fs::create_dir_all(&downloads_dir);
                    let name = core::parse_extension_reference(&url)
                        .unwrap_or_else(|| "extensao".to_string());
                    *path = downloads_dir.join(format!("{name}.crx"));
                } else {
                    let _ = std::fs::create_dir_all(&user_downloads);
                    let suggested = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string();
                    let name = core::download_filename(&url, &suggested);
                    *path = unique_path(&user_downloads, &name);
                    // The final name may carry " (1)": report that one,
                    // the same the completion handler will see.
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or(name);
                    let _ = proxy_download_started.send_event(UserEvent::DownloadStarted {
                        name,
                    });
                }
                log_line(&format!("download iniciado: {url} -> {}", path.display()));
                true
            })
            .with_download_completed_handler(move |url, path, success| {
                let _ = proxy_download.send_event(UserEvent::DownloadCompleted {
                    url,
                    path,
                    success,
                });
            })
            .with_navigation_handler(move |url| {
                // Only web content; block muse://, mailto:, ms-*:, etc.
                // from silently launching other apps. And a web page
                // must never navigate the tab to local files, the
                // password vault or extension pages: those are only
                // reachable from the address bar/menu/favorites.
                let lower = url.to_ascii_lowercase();
                // Trusted origins only: the start page (also the
                // sentinel internal commands set before navigating)
                // and extension pages. Everything else — http(s),
                // data:, blob:, about:blank inherited from an opener
                // — is untrusted and cannot reach privileged schemes.
                let trusted = origin_nav
                    .lock()
                    .map(|current| {
                        *current == core::HOME_URL
                            || (current.to_ascii_lowercase().starts_with("chrome-extension://")
                                && lower.starts_with("chrome-extension://"))
                    })
                    .unwrap_or(false);
                if !trusted
                    && [
                        "file://",
                        "view-source:",
                        "chrome-extension://",
                        "edge://",
                        "data:text/html",
                    ]
                    .iter()
                    .any(|scheme| lower.starts_with(scheme))
                {
                    log_line(&format!("navegacao bloqueada de origem nao confiavel para: {url}"));
                    return false;
                }
                [
                    "https://",
                    "http://",
                    "about:",
                    "data:",
                    "blob:",
                    "file://",
                    "view-source:",
                    "chrome-extension://",
                    "edge://",
                ]
                .iter()
                .any(|scheme| lower.starts_with(scheme))
            });

        let is_home = url == core::HOME_URL;
        builder = if is_home {
            builder.with_html(ui::HOME_HTML)
        } else {
            builder.with_url(url)
        };
        #[cfg(windows)]
        let builder = builder
            .with_browser_extensions_enabled(true)
            .with_extensions_path(self.extensions_dir.clone())
            // wry's defaults disable the built-in PDF viewer
            // (msPdfOOUI); keep the other defaults, enable PDF.
            .with_additional_browser_args(
                "--disable-features=msWebOOUI",
            );
        let webview = builder.build_as_child(&self.window)?;
        #[cfg(windows)]
        {
            enable_passwords(&webview, !self.incognito);
            hook_download_progress(&webview, self.proxy.clone());
            hook_fullscreen(&webview, id, self.proxy.clone());
            hook_source_changed(&webview, id, self.proxy.clone());
        }

        Ok(Tab {
            id,
            origin,
            token,
            webview,
            title: if is_home {
                "Nova guia".to_string()
            } else {
                core::host_of(url)
            },
            url: url.to_string(),
            loading: !is_home,
            zoom: 1.0,
            pinned: false,
            muted: false,
            pending_url: None,
            hidden_since: None,
            suspended: false,
        })
    }

    fn create_tab(&mut self, url: &str, focus_address: bool) -> Result<(), wry::Error> {
        let tab = self.build_tab(url)?;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.note_visibility();
        self.layout();
        self.push_state();
        self.save_store();
        if focus_address {
            let _ = self
                .chrome
                .evaluate_script("window.__focusAddress && window.__focusAddress()");
        } else if let Some(tab) = self.active_tab() {
            let _ = tab.webview.focus();
        }
        Ok(())
    }

    /// Keep one hidden blank webview ready for new-window requests.
    fn create_spare(&mut self) {
        if self.spare.is_some() {
            return;
        }
        if let Ok(tab) = self.build_tab("about:blank") {
            #[cfg(windows)]
            if let Ok(mut guard) = self.spare_slot.lock() {
                *guard = Some(tab.webview.webview());
            }
            self.spare = Some(tab);
            self.layout();
        }
    }

    fn close_tab(&mut self, id: Option<u64>) {
        let index = match id {
            Some(id) => self.tabs.iter().position(|t| t.id == id),
            None => Some(self.active),
        };
        let Some(index) = index else { return };
        if index >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(index);
        if removed.url != core::HOME_URL {
            self.closed_urls.push(removed.url.clone());
            if self.closed_urls.len() > 20 {
                self.closed_urls.remove(0);
            }
        }
        drop(removed);
        if self.tabs.is_empty() {
            // Closing the last tab opens a fresh start page instead of
            // quitting, so an accidental Ctrl+W loses nothing.
            let _ = self.create_tab(core::HOME_URL, true);
            return;
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if index < self.active {
            self.active -= 1;
        }
        self.note_visibility();
        self.wake_active();
        self.layout();
        self.push_state();
        self.save_store();
        if let Some(tab) = self.active_tab() {
            let _ = tab.webview.focus();
        }
    }

    /// Track how long each tab has been hidden, for suspension.
    fn note_visibility(&mut self) {
        let now = std::time::Instant::now();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i == self.active {
                tab.hidden_since = None;
                tab.suspended = false;
            } else if tab.hidden_since.is_none() {
                tab.hidden_since = Some(now);
            }
        }
    }

    /// Suspend tabs hidden for over a minute so their timers/media
    /// stop competing with the visible page. Never the active tab,
    /// never while a download runs or audio is playing; showing the
    /// tab again resumes it (WebView2 resumes on visibility).
    fn suspend_hidden_tabs(&mut self) {
        if self.downloads.iter().any(|d| !d.done) {
            return;
        }
        let now = std::time::Instant::now();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i == self.active || tab.suspended || tab.loading
                || tab.pending_url.is_some() {
                continue;
            }
            let hidden_long = tab.hidden_since
                .map(|t| now.duration_since(t).as_secs() >= 60)
                .unwrap_or(false);
            if !hidden_long {
                continue;
            }
            #[cfg(windows)]
            {
                if tab_playing_audio(&tab.webview) {
                    continue;
                }
                let proxy = self.proxy.clone();
                let id = tab.id;
                if try_suspend_tab(&tab.webview, move |ok| {
                    let _ = proxy.send_event(UserEvent::Suspended { tab: id, ok });
                }) {
                    tab.suspended = true;
                }
            }
        }
    }

    fn wake_active(&mut self) {
        // Lazy restored tabs only load when first shown.
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if let Some(url) = tab.pending_url.take() {
                tab.loading = true;
                if let Ok(mut origin) = tab.origin.lock() {
                    // Only privileged targets get the trusted sentinel; a
                // web page must stay untrusted across redirects.
                *origin = if is_privileged(&url) || url == core::HOME_URL {
                        core::HOME_URL.to_string()
                    } else {
                        url.clone()
                    };
                }
                if url == core::HOME_URL {
                    let _ = tab.webview.load_html(ui::HOME_HTML);
                } else {
                    let _ = tab.webview.load_url(&url);
                }
            }
        }
    }

    fn activate(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = index;
        self.note_visibility();
        self.wake_active();
        self.layout();
        self.push_state();
        self.save_store();
        if let Some(tab) = self.active_tab() {
            let _ = tab.webview.focus();
        }
    }

    fn navigate_active(&mut self, input: &str) {
        if input.trim().eq_ignore_ascii_case("chrome://extensions") {
            let _ = self
                .chrome
                .evaluate_script("window.__openExtensions && window.__openExtensions()");
            return;
        }
        let url = core::normalize_address_with_engine(input, &self.store.search_engine.clone());
        self.suppress_session = false;
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if let Ok(mut origin) = tab.origin.lock() {
            // Internal navigation to a privileged target is trusted
            // via the HOME sentinel; web targets keep their URL as
            // origin so the page stays untrusted.
            *origin = if is_privileged(&url) { core::HOME_URL.to_string() } else { url.clone() };
        }
        if url == core::HOME_URL {
            let _ = tab.webview.load_html(ui::HOME_HTML);
            tab.title = "Nova guia".to_string();
            tab.loading = false;
        } else {
            let _ = tab.webview.load_url(&url);
            tab.loading = true;
        }
        tab.url = url;
        let _ = tab.webview.focus();
        self.push_state();
        self.save_store();
    }

    /// Native WebView2 navigation (works in PDF viewer and edge://
    /// pages where page JS does not run), JS fallback elsewhere.
    fn native_nav(&self, action: NavAction) {
        #[cfg(windows)]
        if let Some(tab) = self.active_tab() {
            let core = tab.webview.webview();
            let result = unsafe {
                match action {
                    NavAction::Back => core.GoBack(),
                    NavAction::Forward => core.GoForward(),
                    NavAction::Reload => core.Reload(),
                }
            };
            if result.is_ok() {
                return;
            }
        }
        self.eval_active(match action {
            NavAction::Back => "history.back()",
            NavAction::Forward => "history.forward()",
            NavAction::Reload => "location.reload()",
        });
    }

    fn eval_active(&self, script: &str) {
        if let Some(tab) = self.active_tab() {
            let _ = tab.webview.evaluate_script(script);
        }
    }

    fn set_zoom(&mut self, factor: Option<f64>) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.zoom = match factor {
                Some(f) => (tab.zoom * f).clamp(0.25, 5.0),
                None => 1.0,
            };
            let zoom = tab.zoom;
            let _ = tab.webview.zoom(zoom);
        }
        self.push_state();
    }

    fn toggle_favorite(&mut self) {
        let Some(tab) = self.active_tab() else { return };
        if tab.url == core::HOME_URL {
            return;
        }
        let (url, title) = (tab.url.clone(), tab.title.clone());
        if let Some(pos) = self.store.favorites.iter().position(|f| f.url == url) {
            self.store.favorites.remove(pos);
        } else {
            self.store.favorites.push(Entry { title, url });
        }
        self.save_store();
        self.push_state();
    }

    fn toast(&self, message: &str) {
        let text = serde_json::to_string(message).unwrap_or_else(|_| "\"\"".into());
        let _ = self
            .chrome
            .evaluate_script(&format!("window.__toast && window.__toast({text})"));
    }

    /// Download a regular file ourselves when the engine interrupts
    /// its download, saving into the user's Downloads folder.
    fn download_file_fallback(&mut self, url: &str) {
        let name = core::download_filename(url, "");
        self.toast(&format!("Baixando {name} pelo caminho reserva..."));
        let proxy = self.proxy.clone();
        let url = url.to_string();
        std::thread::spawn(move || {
            // SSRF check (DNS) inside the thread: slow DNS must not
            // freeze the window. The fallback runs outside Chromium's
            // protections, so never aim it at the local network.
            if !is_public_http_url(&url) {
                log_line(&format!("download reserva recusado (rede local/privada): {url}"));
                let _ = proxy.send_event(UserEvent::Toast(
                    "Download recusado por segurança (endereço de rede local).".to_string(),
                ));
                return;
            }
            let dir = user_downloads_dir();
            let _ = std::fs::create_dir_all(&dir);
            let file = unique_path(&dir, &name);
            let ok = fetch_to_file(&url, &file);
            if ok {
                mark_of_the_web(&file);
            } else {
                let _ = std::fs::remove_file(&file);
            }
            log_line(&format!(
                "download reserva {}: {url} -> {}",
                if ok { "ok" } else { "falhou" },
                file.display()
            ));
            let _ = proxy.send_event(UserEvent::DownloadCompleted {
                url: String::new(),
                path: if ok { Some(file) } else { None },
                success: ok,
            });
        });
    }

    /// Download the .crx straight from Google's update server and
    /// install it. The store page's own download gets interrupted by
    /// the engine, so this is the reliable route.
    fn download_and_install_extension(&mut self, id: &str) {
        self.toast("Baixando a extensão da Chrome Web Store...");
        let proxy = self.proxy.clone();
        let dir = self.extensions_dir.with_file_name("ExtensoesDownloads");
        let id = id.to_string();
        std::thread::spawn(move || {
            let result = (|| -> Result<PathBuf, String> {
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let url = core::chrome_store_crx_download_url(&id);
                let file = dir.join(format!("{id}.crx"));
                let agent: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(std::time::Duration::from_secs(60)))
                    .max_redirects(0)
                    .build()
                    .into();
                let mut current = url.clone();
                let mut redirects = 0;
                let mut response = loop {
                    let host_ok = current.to_ascii_lowercase().starts_with("https://")
                        && matches!(
                            muse_browser_core::host_of(&current).to_ascii_lowercase().as_str(),
                            "clients2.google.com" | "clients2.googleusercontent.com"
                        );
                    if !host_ok || !is_public_http_url(&current) {
                        return Err("redirecionamento recusado por segurança".to_string());
                    }
                    let response = agent
                        .get(&current)
                        .header(
                            "User-Agent",
                            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/138.0.0.0 Safari/537.36",
                        )
                        .call()
                        .map_err(|e| {
                            log_line(&format!("extensao {id}: download direto falhou: {e}"));
                            format!("falha ao baixar ({e})")
                        })?;
                    let status = response.status().as_u16();
                    if (300..400).contains(&status) {
                        let location = response
                            .headers()
                            .get("location")
                            .and_then(|v| v.to_str().ok())
                            .ok_or("redirecionamento sem destino")?
                            .to_string();
                        redirects += 1;
                        if redirects > 5 {
                            return Err("redirecionamentos demais".to_string());
                        }
                        current = resolve_redirect(&current, &location);
                        continue;
                    }
                    if status != 200 {
                        return Err(format!("o servidor respondeu HTTP {status}"));
                    }
                    break response;
                };
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(100 * 1024 * 1024)
                    .read_to_vec()
                    .map_err(|e| format!("falha ao baixar ({e})"))?;
                let _ = &bytes;
                if bytes.len() < 4 || (&bytes[..2] != b"PK" && &bytes[..4] != b"Cr24") {
                    return Err("o servidor não devolveu um pacote de extensão".to_string());
                }
                std::fs::write(&file, &bytes).map_err(|e| e.to_string())?;
                Ok(file)
            })();
            let _ = proxy.send_event(match result {
                Ok(file) => UserEvent::ExtensionFileReady(file),
                Err(message) => UserEvent::ExtensionDownloadFailed(message),
            });
        });
    }

    fn refresh_extensions(&mut self) {
        self.extensions = ext::scan_extensions(&self.extensions_dir);
    }

    /// Never install silently: show name + permissions and wait for
    /// the user's explicit confirmation (a site must not be able to
    /// install an extension by triggering a .crx download).
    fn install_extension_file(&mut self, file: &PathBuf, origin: &'static str) {
        // Copy to a private temp file first: what the user confirms
        // is exactly what gets installed (no TOCTOU swap).
        let stem = file
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("extensao")
            .to_string();
        let private_dir = std::env::temp_dir().join(format!(
            "muse-ext-{}-{}",
            std::process::id(),
            make_token(0)
        ));
        let _ = std::fs::create_dir_all(&private_dir);
        let private = private_dir.join(format!("{stem}.crx"));
        if std::fs::metadata(file).map(|m| m.len()).unwrap_or(0) > 200 * 1024 * 1024 {
            self.toast("Pacote da extensão grande demais (limite de 200 MB).");
            return;
        }
        if let Err(e) = std::fs::copy(file, &private) {
            let _ = std::fs::remove_dir_all(&private_dir);
            self.toast(&format!("Não consegui preparar a extensão: {e}"));
            return;
        }
        let file = &private;
        match ext::preview_package(file) {
            Ok(preview) => {
                log_line(&format!(
                    "extensao aguardando confirmacao: {} v{} permissoes={:?}",
                    preview.name, preview.version, preview.permissions
                ));
                if let Some((old_file, _, _)) = self.pending_extension.take() {
                    Self::cleanup_pending_temp(&old_file);
                }
                self.pending_extension = Some((file.clone(), preview, origin));
                self.push_state();
                let _ = self.chrome.evaluate_script(
                    "window.__openExtensionConfirm && window.__openExtensionConfirm()",
                );
            }
            Err(error) => {
                Self::cleanup_pending_temp(&private);
                self.toast(&format!("Não consegui ler a extensão: {error}"));
            }
        }
    }

    fn cleanup_pending_temp(file: &Path) {
        // The private copy lives in %TEMP%\muse-ext-<pid>-<token>\;
        // remove the whole directory, not just the package file.
        if let Some(dir) = file.parent() {
            if dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("muse-ext-"))
                .unwrap_or(false)
            {
                let _ = std::fs::remove_dir_all(dir);
                return;
            }
        }
        let _ = std::fs::remove_file(file);
    }

    fn confirm_extension_install(&mut self) {
        let Some((file, _, _)) = self.pending_extension.take() else {
            return;
        };
        self.push_state();
        self.do_install_extension_file(&file);
        Self::cleanup_pending_temp(&file);
    }

    fn do_install_extension_file(&mut self, file: &PathBuf) {
        match ext::install_from_file(file, &self.extensions_dir) {
            Ok(extension) => {
                log_line(&format!(
                    "extensao instalada em disco: {} v{} id={} pasta={}",
                    extension.name,
                    extension.version,
                    extension.id,
                    extension.path.display()
                ));
                self.refresh_extensions();
                self.push_state();
                self.toast(&format!("Instalando a extensão {}…", extension.name));
                self.load_extension_now(&extension);
            }
            Err(error) => {
                log_line(&format!(
                    "falha ao instalar extensao de {}: {error}",
                    file.display()
                ));
                self.toast(&format!("Não consegui instalar a extensão: {error}"));
            }
        }
    }

    /// Ask WebView2 to load the just-installed extension into the
    /// running profile, reporting the result back as a toast.
    #[cfg(windows)]
    fn remove_extension_native(&self, target_id: &str) {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_13, ICoreWebView2Profile7,
        };
        use webview2_com::{
            BrowserExtensionRemoveCompletedHandler,
            ProfileGetBrowserExtensionsCompletedHandler,
        };
        use windows::core::Interface;
        let target = target_id.to_string();
        let result = (|| -> windows::core::Result<()> {
            let profile = unsafe {
                self.chrome
                    .webview()
                    .cast::<ICoreWebView2_13>()?
                    .Profile()?
                    .cast::<ICoreWebView2Profile7>()?
            };
            let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
                move |_hr, list| {
                    if let Some(list) = list {
                        unsafe {
                            let mut count = 0u32;
                            if list.Count(&mut count).is_ok() {
                                for index in 0..count {
                                    if let Ok(ext) = list.GetValueAtIndex(index) {
                                        let mut id = windows::core::PWSTR::null();
                                        let id = ext
                                            .Id(&mut id)
                                            .ok()
                                            .map(|()| id.to_string().unwrap_or_default())
                                            .unwrap_or_default();
                                        if id == target {
                                            let done =
                                                BrowserExtensionRemoveCompletedHandler::create(
                                                    Box::new(|_hr| Ok(())),
                                                );
                                            let _ = ext.Remove(&done);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Ok(())
                },
            ));
            unsafe { profile.GetBrowserExtensions(&handler) }
        })();
        if let Err(error) = result {
            log_line(&format!("extensao {target_id}: Remove nativo falhou: {error}"));
        }
    }

    #[cfg(not(windows))]
    fn remove_extension_native(&self, _target_id: &str) {}

    #[cfg(windows)]
    fn load_extension_now(&self, extension: &ext::InstalledExtension) {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_13, ICoreWebView2Profile7,
        };
        use webview2_com::ProfileAddBrowserExtensionCompletedHandler;
        use windows::core::{Interface, HSTRING};

        let proxy = self.proxy.clone();
        let name = extension.name.clone();
        let result = (|| -> windows::core::Result<()> {
            let profile = unsafe {
                self.chrome
                    .webview()
                    .cast::<ICoreWebView2_13>()?
                    .Profile()?
                    .cast::<ICoreWebView2Profile7>()?
            };
            let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
                move |hr, extension| {
                    let detail = match (&hr, &extension) {
                        (Ok(()), Some(ext)) => {
                            let mut id = windows::core::PWSTR::null();
                            let id = unsafe { ext.Id(&mut id) }
                                .ok()
                                .map(|()| unsafe { id.to_string().unwrap_or_default() })
                                .unwrap_or_default();
                            format!("id={id}")
                        }
                        (Err(error), _) => format!("erro 0x{:08X}: {error}", error.code().0),
                        _ => "sem detalhes".to_string(),
                    };
                    log_line(&format!("extensao {name}: AddBrowserExtension {detail}"));
                    let _ = proxy.send_event(UserEvent::ExtensionLoaded {
                        name: name.clone(),
                        success: hr.is_ok(),
                        detail,
                    });
                    Ok(())
                },
            ));
            unsafe {
                profile.AddBrowserExtension(&HSTRING::from(extension.path.as_path()), &handler)
            }
        })();
        if let Err(error) = result {
            log_line(&format!(
                "extensao {}: falha ao pedir carregamento: {error}",
                extension.name
            ));
            self.toast(&format!(
                "Extensão guardada, mas o motor não a carregou agora ({error}). Feche e abra o Muse Browser."
            ));
        }
    }

    #[cfg(not(windows))]
    fn load_extension_now(&self, _extension: &ext::InstalledExtension) {}

    /// Commands shared by the chrome UI and in-page shortcuts.
    fn command(&mut self, cmd: &str, value: &serde_json::Value) {
        match cmd {
            "new-tab" => {
                let url = value
                    .get("value")
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.is_empty())
                    .unwrap_or(core::HOME_URL)
                    .to_string();
                let focus = url == core::HOME_URL;
                let _ = self.create_tab(&url, focus);
            }
            "close-tab" => self.close_tab(value.get("id").and_then(|v| v.as_u64())),
            "activate-tab" => {
                if let Some(id) = value.get("id").and_then(|v| v.as_u64()) {
                    if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
                        self.activate(index);
                    }
                }
            }
            "next-tab" if !self.tabs.is_empty() => {
                let next = (self.active + 1) % self.tabs.len();
                self.activate(next);
            }
            "prev-tab" if !self.tabs.is_empty() => {
                let prev = (self.active + self.tabs.len() - 1) % self.tabs.len();
                self.activate(prev);
            }
            "reopen-tab" => {
                if let Some(url) = self.closed_urls.pop() {
                    let _ = self.create_tab(&url, false);
                }
            }
            "navigate" => {
                if let Some(text) = value.get("value").and_then(|v| v.as_str()) {
                    self.navigate_active(text);
                }
            }
            "back" => self.native_nav(NavAction::Back),
            "forward" => self.native_nav(NavAction::Forward),
            "reload" => {
                let is_home = self
                    .active_tab()
                    .map(|t| t.url == core::HOME_URL)
                    .unwrap_or(false);
                if is_home {
                    self.navigate_active(core::HOME_URL);
                } else {
                    if let Some(tab) = self.tabs.get_mut(self.active) {
                        tab.loading = true;
                    }
                    self.native_nav(NavAction::Reload);
                    self.push_state();
                }
            }
            "stop" => {
                if let Some(tab) = self.active_tab() {
                    let _ = tab.webview.evaluate_script("window.stop()");
                }
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.loading = false;
                }
                self.push_state();
            }
            "home" => self.navigate_active(core::HOME_URL),
            "favorite" => self.toggle_favorite(),
            "remove-favorite" => {
                if let Some(url) = value.get("url").and_then(|v| v.as_str()) {
                    self.store.favorites.retain(|f| f.url != url);
                    self.save_store();
                    self.push_state();
                }
            }
            "clear-history" => {
                self.store.history.clear();
                self.save_store();
                self.push_state();
            }
            "zoom-in" => self.set_zoom(Some(1.1)),
            "zoom-out" => self.set_zoom(Some(1.0 / 1.1)),
            "zoom-reset" => self.set_zoom(None),
            "devtools" => {
                if let Some(tab) = self.active_tab() {
                    tab.webview.open_devtools();
                }
            }
            "print" => self.eval_active("window.print()"),
            "fullscreen" => {
                self.fullscreen_by_user = !self.fullscreen;
                self.set_fullscreen(!self.fullscreen);
            }
            "fullscreen-on" => {
                if !self.fullscreen_by_user {
                    self.set_fullscreen(true);
                }
            }
            "fullscreen-off" => {
                // Esc / site exit: also ends a user F11 fullscreen.
                self.fullscreen_by_user = false;
                self.set_fullscreen(false);
            }
            "reveal-chrome" => {
                if self.fullscreen && !self.chrome_revealed {
                    self.chrome_revealed = true;
                    self.layout();
                }
            }
            "hide-chrome" => {
                if self.fullscreen && self.chrome_revealed {
                    self.chrome_revealed = false;
                    self.layout();
                }
            }
            "toggle-bookmarks-bar" => {
                self.store.bookmarks_bar = !self.store.bookmarks_bar;
                self.save_store();
                self.layout();
                self.push_state();
            }
            "duplicate-tab" => {
                let url = value
                    .get("id")
                    .and_then(|v| v.as_u64())
                    .and_then(|id| self.tabs.iter().find(|t| t.id == id))
                    .map(|t| t.url.clone())
                    .or_else(|| self.active_tab().map(|t| t.url.clone()));
                if let Some(url) = url {
                    let _ = self.create_tab(&url, false);
                }
            }
            "downloads-height" => {
                let height = value
                    .get("height")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .clamp(0.0, 240.0);
                if (height - self.downloads_height).abs() > 0.5 {
                    self.downloads_height = height;
                    self.layout();
                }
            }
            "clear-download" => {
                if let Some(name) = value.get("name").and_then(|v| v.as_str()) {
                    self.downloads.retain(|d| d.name != name);
                    self.store.downloads.retain(|d| d.name != name);
                    self.save_store();
                    self.push_state();
                }
            }
            "clear-downloads" => {
                self.downloads.retain(|d| !d.done);
                self.store.downloads.clear();
                self.save_store();
                self.push_state();
                self.toast("Lista de downloads limpa. Os arquivos continuam na pasta Downloads.");
            }
            "show-download" => {
                if let Some(path) = value.get("value").and_then(|v| v.as_str()) {
                    let known = self.downloads.iter().any(|d| d.path == path)
                        || self.store.downloads.iter().any(|d| d.path == path);
                    if known && Path::new(path).exists() {
                        reveal_in_explorer(path);
                    }
                }
            }
            "open-file" => {
                if let Some(file) = pick_open_file() {
                    let url = file_url(&file);
                    let _ = self.create_tab(&url, false);
                }
            }
            "gpu" => {
                let _ = self.create_tab("edge://gpu", false);
            }
            "incognito" => spawn_self(&["--anonimo"]),
            "new-window" => spawn_self(&["--nova-janela"]),
            "downloads" => {
                let _ = self
                    .chrome
                    .evaluate_script("window.__openDownloads && window.__openDownloads()");
            }
            "history-panel" => {
                let _ = self
                    .chrome
                    .evaluate_script("window.__openHistory && window.__openHistory()");
            }
            "set-search-engine" => {
                if let Some(engine) = value.get("value").and_then(|v| v.as_str()) {
                    if !["google", "bing", "duckduckgo", "brave"].contains(&engine) {
                        return;
                    }
                    self.store.search_engine = engine.to_string();
                    self.save_store();
                    self.push_state();
                    self.toast("Motor de busca atualizado.");
                }
            }
            "clear-browsing-data" => {
                self.closed_urls.clear();
                self.suppress_session = true;
                self.store.history.clear();
                self.store.session.clear();
                self.store.session_pinned.clear();
                self.store.downloads.clear();
                self.downloads.retain(|d| !d.done);
                self.save_store();
                clear_browsing_data(&self.chrome);
                self.push_state();
                self.toast("Histórico e cookies limpos.");
            }
            "pin-tab" => {
                if let Some(id) = value.get("id").and_then(|v| v.as_u64()) {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                        tab.pinned = !tab.pinned;
                    }
                    self.save_store();
                    self.push_state();
                }
            }
            "mute-tab" => {
                if let Some(id) = value.get("id").and_then(|v| v.as_u64()) {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                        tab.muted = !tab.muted;
                        let muted = tab.muted;
                        set_muted(&tab.webview, muted);
                    }
                    self.push_state();
                }
            }
            "close-other-tabs" => {
                if let Some(id) = value.get("id").and_then(|v| v.as_u64()) {
                    // Activate the survivor first: otherwise each close
                    // would wake (load) a tab that is about to die.
                    if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
                        self.activate(index);
                    }
                    let ids: Vec<u64> = self
                        .tabs
                        .iter()
                        .filter(|t| t.id != id && !t.pinned)
                        .map(|t| t.id)
                        .collect();
                    for other in ids {
                        self.close_tab(Some(other));
                    }
                }
            }
            "close-right-tabs" => {
                if let Some(id) = value.get("id").and_then(|v| v.as_u64()) {
                    if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
                        let ids: Vec<u64> = self.tabs[index + 1..]
                            .iter()
                            .filter(|t| !t.pinned)
                            .map(|t| t.id)
                            .collect();
                        if self.active > index {
                            self.activate(index);
                        }
                        for other in ids {
                            self.close_tab(Some(other));
                        }
                    }
                }
            }
            "save-page" => {
                self.eval_active(
                    "(() => { const blob = new Blob(['<!doctype html>\n' + document.documentElement.outerHTML], {type:'text/html'}); const a = document.createElement('a'); a.href = URL.createObjectURL(blob); a.download = (document.title || 'pagina').replace(/[\\/:*?\"<>|]/g,'_') + '.html'; a.click(); })()",
                );
            }
            "view-source" => {
                if let Some(url) = self.active_tab().map(|t| t.url.clone()) {
                    let _ = self.create_tab(&format!("view-source:{url}"), false);
                }
            }
            "pip" => {
                self.eval_active(
                    "(() => { const v = document.querySelector('video'); if (v) { v.requestPictureInPicture && v.requestPictureInPicture(); } })()",
                );
            }
            "translate" => {
                if let Some(url) = self.active_tab().map(|t| t.url.clone()) {
                    if url.starts_with("http") {
                        let target = format!(
                            "https://translate.google.com/translate?sl=auto&tl=pt&u={}",
                            percent_encode(&url)
                        );
                        let _ = self.create_tab(&target, false);
                    }
                }
            }
            "uninstall-extension" => {
                if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
                    if let Some(ext) = self.extensions.iter().find(|e| e.id == id).cloned() {
                        // Never delete through a junction/symlink that
                        // points outside the extensions folder.
                        let inside = match (
                            ext.path.canonicalize(),
                            self.extensions_dir.canonicalize(),
                        ) {
                            (Ok(path), Ok(dir)) => path != dir && path.starts_with(&dir),
                            _ => false,
                        };
                        if !inside {
                            self.toast("Recusei remover: caminho fora da pasta de extensões.");
                            return;
                        }
                        self.remove_extension_native(&ext.id);
                        let _ = std::fs::remove_dir_all(&ext.path);
                        self.refresh_extensions();
                        self.push_state();
                        self.toast(&format!("Extensão {} removida.", ext.name));
                    }
                }
            }
            "confirm-extension-install" => self.confirm_extension_install(),
            "cancel-extension-install" => {
                if let Some((file, preview, _)) = self.pending_extension.take() {
                    Self::cleanup_pending_temp(&file);
                    self.toast(&format!("Instalação de {} cancelada.", preview.name));
                }
                self.push_state();
            }
            "toggle-compact" => {
                self.store.compact = !self.store.compact;
                self.save_store();
                self.layout();
                self.push_state();
                self.toast(if self.store.compact {
                    "Modo compacto ligado: guias e endereço numa fileira só."
                } else {
                    "Modo compacto desligado."
                });
            }
            "toggle-restore-tabs" => {
                self.store.restore_tabs = !self.store.restore_tabs;
                self.save_store();
                self.push_state();
                self.toast(if self.store.restore_tabs {
                    "Ao abrir, o Muse Browser vai restaurar as guias da última sessão."
                } else {
                    "Ao abrir, o Muse Browser vai começar na página inicial."
                });
            }
            "passwords" => {
                let _ = self.create_tab("edge://settings/passwords", false);
                self.toast("Senhas ficam guardadas no perfil do Muse Browser, neste PC. Faça login num site e o navegador guarda e preenche sozinho na próxima visita.");
            }
            "find" => {
                if let Some(text) = value.get("text").and_then(|v| v.as_str()) {
                    let back = value
                        .get("back")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let needle = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into());
                    self.eval_active(&format!(
                        "window.find({needle}, false, {back}, true, false, false, false)"
                    ));
                }
            }
            "focus-address" => {
                let _ = self
                    .chrome
                    .evaluate_script("window.__focusAddress && window.__focusAddress()");
            }
            "focus-page" => {
                if let Some(tab) = self.active_tab() {
                    let _ = tab.webview.focus();
                }
            }
            "open-store" => {
                let _ = self.create_tab("https://chromewebstore.google.com/", false);
            }
            "install-from-store" => {
                let value = value.get("value").and_then(|v| v.as_str()).unwrap_or("");
                match core::parse_extension_reference(value) {
                    Some(id) => self.download_and_install_extension(&id),
                    None => self.toast(
                        "Não reconheci esse link. Cole o endereço da página da extensão na Chrome Web Store.",
                    ),
                }
            }
            "install-extension-file" => {
                if let Some(file) = pick_extension_file() {
                    self.install_extension_file(&file, "local");
                }
            }
            "open-downloads-folder" => {
                let dir = user_downloads_dir();
                let _ = std::fs::create_dir_all(&dir);
                open_folder(&dir);
            }
            "open-extensions-folder" => {
                let _ = std::fs::create_dir_all(&self.extensions_dir);
                open_folder(&self.extensions_dir);
            }
            "open-extension" => {
                let id = value.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let page = value.get("page").and_then(|v| v.as_str()).unwrap_or("");
                let valid_ext = self.extensions.iter().any(|e| e.id == id);
                let safe_page = !page.is_empty()
                    && !page.contains("..")
                    && !page.starts_with('/')
                    && page
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c));
                if valid_ext && safe_page {
                    self.navigate_active(&format!("chrome-extension://{id}/{page}"));
                }
            }
            "check-updates" => {
                if self.incognito || self.read_only_store {
                    self.toast("Atualizações são gerenciadas na janela principal do Muse Browser.");
                } else if let Some((version, _)) = &self.update_ready {
                    self.toast(&format!(
                        "A atualização {version} já está baixada: menu \u{2192} Reiniciar para atualizar."
                    ));
                } else {
                    update::spawn_manual_check(self.proxy.clone());
                }
            }
            "restart-update" => {
                if self.incognito || self.read_only_store {
                    self.toast("Atualizações são gerenciadas na janela principal do Muse Browser.");
                } else if let Some((version, path)) = self.update_ready.take() {
                    match update::apply_update(&path) {
                        Ok(()) => {
                            self.close_reason =
                                format!("reiniciar para atualizar para {version}");
                            self.close_requested = true;
                        }
                        Err(error) => {
                            log_line(&format!("atualizacao: aplicar falhou: {error}"));
                            self.toast(&format!("Não consegui aplicar a atualização: {error}"));
                            self.update_ready = Some((version, path));
                        }
                    }
                }
            }
            "panel" => {
                let height = value
                    .get("height")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .clamp(0.0, 640.0);
                self.panel_height = height;
                self.layout();
            }
            "toast-height" => {
                // The toast lives in the chrome webview, whose height is
                // only the tab strip + toolbar: without expanding it,
                // the toast is clipped by the page webview below and
                // download/extension notices are effectively invisible.
                let height = value
                    .get("height")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .clamp(0.0, 180.0);
                self.toast_height = height;
                self.layout();
            }
            _ => {}
        }
    }

    fn handle_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::ChromeReady => {
                self.layout();
                self.last_state_json.borrow_mut().clear();
                *self.last_state_sig.borrow_mut() = 0;
                *self.sent_slice_sigs.borrow_mut() = [0; 4];
                self.push_state();
            }
            UserEvent::Chrome(message) => {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&message) {
                    if let Some(cmd) = value.get("cmd").and_then(|v| v.as_str()) {
                        let cmd = cmd.to_string();
                        self.command(&cmd, &value);
                    }
                }
            }
            UserEvent::Content { tab: id, message } => {
                let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
                    return;
                };
                // Page scripts can reach window.ipc, so only accept
                // messages carrying this tab's secret token.
                let Some(rest) = message
                    .strip_prefix(&tab.token)
                    .and_then(|m| m.strip_prefix(':'))
                else {
                    return;
                };
                let rest = rest.to_string();
                if let Some(query) = rest.strip_prefix("search:") {
                    // Only the start page may use this channel; a web
                    // page calling __museSearch must not navigate.
                    let query = query.to_string();
                    let from_home = self
                        .tabs
                        .iter()
                        .find(|t| t.id == id)
                        .map(|t| t.url == core::HOME_URL)
                        .unwrap_or(false);
                    if from_home && self.active_tab().map(|t| t.id) == Some(id) {
                        self.navigate_active(&query);
                    }
                } else if let Some(action) = rest.strip_prefix("shortcut:") {
                    let action = action.to_string();
                    // Allowlist: page shortcuts must never reach
                    // privileged commands (confirm extension install,
                    // clear data, passwords, open file...).
                    const SHORTCUTS: &[&str] = &[
                        "new-tab", "close-tab", "reopen-tab", "next-tab", "prev-tab",
                        "focus-address", "reload", "find", "favorite", "print",
                        "zoom-in", "zoom-out", "zoom-reset", "back", "forward",
                        "devtools", "fullscreen", "fullscreen-on", "fullscreen-off",
                        "reveal-chrome", "hide-chrome", "toggle-bookmarks-bar",
                        "duplicate-tab", "open-file", "incognito", "new-window",
                        "downloads", "history-panel", "save-page", "view-source",
                    ];
                    if !SHORTCUTS.contains(&action.as_str())
                        || self.active_tab().map(|t| t.id) != Some(id)
                    {
                        log_line(&format!("atalho recusado: {action}"));
                        return;
                    }
                    if action == "find" {
                        let _ = self
                            .chrome
                            .evaluate_script("window.__openFind && window.__openFind()");
                    } else {
                        self.command(&action, &serde_json::Value::Null);
                    }
                }
            }
            UserEvent::PushState => self.push_state(),
            UserEvent::SuspendCheck => self.suspend_hidden_tabs(),
            UserEvent::Suspended { tab: id, ok } => {
                if let Some(tab) = self.tab_mut(id) {
                    tab.suspended = ok;
                }
                if ok {
                    log_line("guia oculta suspensa (economia de CPU/memoria)");
                }
            }
            UserEvent::Toast(message) => self.toast(&message),
            UserEvent::OpenUrl(url) => {
                let lower = url.to_ascii_lowercase();
                if !(lower.starts_with("https://")
                    || lower.starts_with("http://")
                    || url == core::HOME_URL)
                {
                    log_line(&format!("abertura externa recusada: {url}"));
                    return;
                }
                self.window.set_minimized(false);
                self.window.set_focus();
                let _ = self.create_tab(&url, false);
            }
            UserEvent::SourceChanged { tab: id, url } => {
                if self.tabs.iter().any(|t| t.id == id && t.pending_url.is_some()) {
                    return;
                }
                // URL comes from the engine, never from page script:
                // a site cannot spoof the address bar.
                let mut changed = false;
                if let Some(tab) = self.tab_mut(id) {
                    if !(url == "about:blank" && tab.url == core::HOME_URL) {
                        if let Ok(mut origin) = tab.origin.lock() {
                            *origin = url.clone();
                        }
                        changed = tab.url != url;
                        tab.url = url;
                    }
                }
                if !changed {
                    return;
                }
                // Browsing again after "clear data": save the session.
                self.suppress_session = false;
                // Persist SPA route changes (dedup avoids disk churn).
                self.save_store();
                self.push_state();
            }
            UserEvent::Title { tab: id, title } => {
                // Ignore the about:blank placeholder of lazy tabs.
                if self.tabs.iter().any(|t| t.id == id && t.pending_url.is_some()) {
                    return;
                }
                let mut history_url = None;
                if let Some(tab) = self.tab_mut(id) {
                    if !title.trim().is_empty() {
                        tab.title = title.clone();
                        history_url = Some(tab.url.clone());
                    }
                }
                if let Some(url) = history_url {
                    if self.store.history.first().map(|e| e.url.as_str()) == Some(url.as_str()) {
                        self.store.history[0].title = title;
                        self.save_store();
                    }
                }
                self.push_state();
            }
            UserEvent::PageLoad {
                tab: id,
                finished,
                url,
            } => {
                if self.tabs.iter().any(|t| t.id == id && t.pending_url.is_some()) {
                    return;
                }
                let mut record = None;
                if let Some(tab) = self.tab_mut(id) {
                    tab.loading = !finished;
                    if !(url == "about:blank" && tab.url == core::HOME_URL) {
                        if let Ok(mut origin) = tab.origin.lock() {
                            *origin = url.clone();
                        }
                        tab.url = url.clone();
                    }
                    if finished {
                        record = Some((tab.title.clone(), tab.url.clone()));
                    }
                }
                if let Some((title, url)) = record {
                    self.record_history(&title, &url);
                }
                self.push_state();
            }
            UserEvent::Fullscreen { tab: id, on } => {
                // Only the active tab drives the window, and a site
                // leaving fullscreen never undoes the user's F11.
                if self.active_tab().map(|t| t.id) != Some(id) {
                    return;
                }
                log_line(&format!("tela cheia do site: {on}"));
                if on {
                    if !self.fullscreen_by_user {
                        self.set_fullscreen(true);
                    }
                } else if !self.fullscreen_by_user {
                    self.set_fullscreen(false);
                }
            }
            UserEvent::DownloadStarted { name } => {
                if !self.downloads.iter().any(|d| d.name == name && !d.done) {
                    self.downloads.push(DownloadInfo {
                        name: name.clone(),
                        received: 0,
                        total: 0,
                        done: false,
                        path: String::new(),
                    });
                    while self.downloads.len() > 50 {
                        self.downloads.remove(0);
                    }
                }
                self.push_state();
                self.toast(&format!("Download iniciado: {name} (pasta Downloads)"));
            }
            UserEvent::DownloadProgress {
                name,
                received,
                total,
            } => {
                match self.downloads.iter_mut().find(|d| d.name == name && !d.done) {
                    Some(info) => {
                        info.received = received;
                        if total > 0 {
                            info.total = total;
                        }
                    }
                    None => self.downloads.push(DownloadInfo {
                        name,
                        received,
                        total,
                        done: false,
                        path: String::new(),
                    }),
                }
                while self.downloads.len() > 6 {
                    match self.downloads.iter().position(|d| d.done) {
                        Some(pos) => {
                            self.downloads.remove(pos);
                        }
                        None => break,
                    }
                }
                self.push_state();
            }
            UserEvent::DownloadCompleted { url, path, success } => {
                log_line(&format!(
                    "download {}: {url} -> {:?}",
                    if success { "concluido" } else { "interrompido" },
                    path
                ));
                if core::is_chrome_store_crx_url(&url) {
                    if success {
                        if let Some(file) = path {
                            // File stays until the user confirms/cancels.
                            self.install_extension_file(&file, "store");
                        }
                    } else if let Some(id) = core::parse_extension_reference(&url) {
                        // The engine interrupted the store download;
                        // fetch the package directly instead.
                        self.download_and_install_extension(&id);
                    } else {
                        self.toast(
                            "O download da extensão foi interrompido. Abra Menu → Extensões e use Instalar a extensão desta página.",
                        );
                    }
                } else if success {
                    if let Some(file) = path {
                        if let Some(name) = file.file_name().and_then(|n| n.to_str()) {
                            let name = name.to_string();
                            let full_path = file.to_string_lossy().to_string();
                            match self.downloads.iter_mut().find(|d| d.name == name) {
                                Some(info) => {
                                    info.done = true;
                                    info.path = full_path.clone();
                                    if info.total > 0 {
                                        info.received = info.total;
                                    }
                                }
                                None => self.downloads.push(DownloadInfo {
                                    name: name.clone(),
                                    received: 0,
                                    total: 0,
                                    done: true,
                                    path: full_path.clone(),
                                }),
                            }
                            self.store.downloads.retain(|d| d.path != full_path);
                            self.store.downloads.push(DownloadRecord {
                                name: name.clone(),
                                path: full_path,
                            });
                            while self.store.downloads.len() > 50 {
                                self.store.downloads.remove(0);
                            }
                            self.save_store();
                            mark_of_the_web(&file);
                            self.push_state();
                            let lower = name.to_ascii_lowercase();
                            if [".exe", ".msi", ".bat", ".cmd", ".ps1", ".scr", ".com", ".jar"]
                                .iter()
                                .any(|ext| lower.ends_with(ext))
                            {
                                self.toast(&format!(
                                    "Download concluído: {name} — é um programa, só execute se confiar na fonte."
                                ));
                            } else {
                                self.toast(&format!("Download concluído: {name}"));
                            }
                        }
                    }
                } else if url.is_empty() {
                    self.toast("Não consegui baixar o arquivo. Veja %APPDATA%\\MuseBrowser\\log.txt.");
                } else {
                    // Engine refused/interrupted: fetch it ourselves,
                    // but never override a user cancellation. The COM
                    // interrupt reason may land just after this event,
                    // so decide after a short grace period.
                    let proxy = self.proxy.clone();
                    let url = url.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(800));
                        if download_was_cancelled(&url) {
                            log_line("download cancelado pelo usuario: reserva nao disparado");
                            let _ = proxy.send_event(UserEvent::Toast(
                                "Download cancelado.".to_string(),
                            ));
                        } else {
                            let _ = proxy.send_event(UserEvent::FallbackDownload(url));
                        }
                    });
                }
            }
            UserEvent::FallbackDownload(url) => self.download_file_fallback(&url),
            UserEvent::DownloadAborted(path) => {
                // Drop the stuck progress row and the empty placeholder
                // that unique_path() reserved.
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    self.downloads.retain(|d| d.done || d.name != name);
                }
                if std::fs::metadata(&path).map(|m| m.len() == 0).unwrap_or(false) {
                    let _ = std::fs::remove_file(&path);
                }
                self.push_state();
            }
            UserEvent::ExtensionFileReady(file) => {
                self.install_extension_file(&file, "store");
            }
            UserEvent::ExtensionDownloadFailed(message) => {
                log_line(&format!("extensao: download falhou: {message}"));
                self.toast(&format!(
                    "Não consegui baixar a extensão: {message}. Confira a internet e tente de novo em Menu → Extensões."
                ));
            }
            UserEvent::ExtensionLoaded { name, success, detail } => {
                self.refresh_extensions();
                self.push_state();
                if success {
                    self.toast(&format!(
                        "Extensão {name} instalada. Ela fica em Menu → Extensões."
                    ));
                } else {
                    self.toast(&format!(
                        "A extensão {name} foi guardada, mas o motor recusou carregá-la ({detail}). Feche e abra o navegador para tentar de novo."
                    ));
                }
            }
            UserEvent::UpdateStatus(text) => {
                self.update_status = text;
                self.push_state();
            }
            UserEvent::UpdateReady { version, path } => {
                self.update_status =
                    format!("Atualização {version} pronta. Reinicie para aplicar.");
                self.update_ready = Some((version.clone(), path));
                self.push_state();
                self.toast(&format!(
                    "Atualização {version} pronta: menu \u{2192} Reiniciar para atualizar."
                ));
            }
            UserEvent::NewWindowAdopted(url) => {
                // WebView2 is already navigating the spare webview
                // (preserving any form POST); just adopt it as a tab.
                if let Some(mut tab) = self.spare.take() {
                    if !url.is_empty() && url != "about:blank" {
                        tab.title = core::host_of(&url);
                        tab.url = url;
                        tab.loading = true;
                    }
                    if tab.title.is_empty() {
                        tab.title = "Nova guia".to_string();
                    }
                    self.tabs.push(tab);
                    self.active = self.tabs.len() - 1;
                    self.layout();
                    self.save_store();
                    self.push_state();
                    if let Some(tab) = self.active_tab() {
                        let _ = tab.webview.focus();
                    }
                    self.create_spare();
                } else if !url.is_empty() {
                    let _ = self.create_tab(&url, false);
                }
            }
            UserEvent::NewWindow(url) => {
                let target = if url.is_empty() || url == "about:blank" {
                    core::HOME_URL.to_string()
                } else {
                    url
                };
                let _ = self.create_tab(&target, false);
            }
        }
    }
}

impl Browser {
    /// Flush the store (and wipe the incognito profile) before exit;
    /// shared by the native close request and our own title-bar ✕.
    fn shutdown(&mut self) {
        self.save_store();
        let (ack_tx, ack_rx) = std::sync::mpsc::channel::<()>();
        let _ = self
            .store_tx
            .send((self.store_path.clone(), String::new(), Some(ack_tx)));
        let _ = ack_rx.recv_timeout(std::time::Duration::from_secs(2));
        if self.incognito {
            let dir = std::env::temp_dir().join(format!(
                "MuseBrowserAnonimo-{}",
                std::process::id()
            ));
            let mut removed = false;
            for _ in 0..5 {
                if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
                    removed = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            if !removed {
                // Process is ending; unsilence so the failure (not
                // any URL) reaches the log. The >1h sweep cleans up.
                LOG_SILENCED.store(false, std::sync::atomic::Ordering::Relaxed);
                log_line("anonimo: nao consegui apagar o perfil temporario ao sair; varredura futura remove");
            }
        }
    }
}

static CANCELLED_DOWNLOADS: std::sync::Mutex<Option<std::collections::HashSet<String>>> =
    std::sync::Mutex::new(None);

fn mark_download_cancelled(url: &str) {
    if let Ok(mut guard) = CANCELLED_DOWNLOADS.lock() {
        guard.get_or_insert_with(Default::default).insert(url.to_string());
    }
}
fn download_was_cancelled(url: &str) -> bool {
    CANCELLED_DOWNLOADS.lock()
        .map(|mut g| g.as_mut().map(|set| set.remove(url)).unwrap_or(false))
        .unwrap_or(false)
}

#[cfg(windows)]
fn pick_extension_file() -> Option<PathBuf> {
    pick_file(
        &[
            "Extensões do Chrome (*.crx;*.zip)",
            "*.crx;*.zip",
            "Todos os arquivos (*.*)",
            "*.*",
        ],
        "Escolha o arquivo da extensão (.crx ou .zip)",
    )
}

/// Local path -> file:// URL, percent-encoding each segment
/// (spaces, accents, #) while keeping separators and drive colon.
fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let encoded: Vec<String> = raw
        .split('/')
        .map(|seg| {
            if seg.len() == 2 && seg.as_bytes()[1] == b':' {
                seg.to_string()
            } else {
                security::percent_encode(seg)
            }
        })
        .collect();
    format!("file:///{}", encoded.join("/").trim_start_matches('/'))
}

#[cfg(windows)]
fn pick_open_file() -> Option<PathBuf> {
    pick_file(
        &[
            "PDF e documentos (*.pdf;*.html;*.htm;*.txt)",
            "*.pdf;*.html;*.htm;*.txt",
            "Todos os arquivos (*.*)",
            "*.*",
        ],
        "Abrir arquivo no Muse Browser",
    )
}

#[cfg(not(windows))]
fn pick_open_file() -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn pick_file(parts: &[&str], title_text: &str) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OPENFILENAMEW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST,
    };
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    // Filter pairs (label, pattern) separated by embedded NULs.
    let mut filter: Vec<u16> = Vec::new();
    for part in parts {
        filter.extend(part.encode_utf16());
        filter.push(0);
    }
    filter.push(0);
    let mut file_buffer = vec![0u16; 4096];
    let title = wide(title_text);
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrFile = file_buffer.as_mut_ptr();
    dialog.nMaxFile = file_buffer.len() as u32;
    dialog.lpstrTitle = title.as_ptr();
    dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    let chosen = unsafe { GetOpenFileNameW(&mut dialog) } != 0;
    if !chosen {
        return None;
    }
    let end = file_buffer.iter().position(|&c| c == 0).unwrap_or(0);
    if end == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&file_buffer[..end])))
}

#[cfg(not(windows))]
fn pick_extension_file() -> Option<PathBuf> {
    None
}

/// Explorer needs the quotes around the path only, not around the
/// whole "/select,..." argument (which breaks paths with spaces).
fn reveal_in_explorer(path: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{path}\""))
            .spawn();
    }
    #[cfg(not(windows))]
    let _ = path;
}

fn open_folder(path: &PathBuf) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

#[cfg(windows)]
fn message_box(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn message_box(title: &str, text: &str) {
    eprintln!("{title}: {text}");
}

/// Returns false when another instance already holds the profile.
#[cfg(windows)]
fn claim_single_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = "Local\\MuseBrowserSingleInstance"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        // Intentionally leak the handle: the mutex must live as long as
        // the process does.
        !handle.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

#[cfg(not(windows))]
fn claim_single_instance() -> bool {
    true
}


/// HTML5 fullscreen (YouTube etc.): the engine tells the host via
/// ContainsFullScreenElementChanged; the host must put the window
/// itself into fullscreen so the element fills the screen.
#[cfg(windows)]
fn hook_source_changed(webview: &WebView, tab_id: u64, proxy: EventLoopProxy<UserEvent>) {
    use webview2_com::SourceChangedEventHandler;
    use windows::core::PWSTR;
    let core = webview.webview().clone();
    let result = unsafe {
        let mut token = 0i64;
        core.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    let mut uri = PWSTR::null();
                    if let Ok(()) = sender.Source(&mut uri) {
                        let url = uri.to_string().unwrap_or_default();
                        let _ = proxy.send_event(UserEvent::SourceChanged {
                            tab: tab_id,
                            url,
                        });
                    }
                }
                Ok(())
            })),
            &mut token,
        )
    };
    if let Err(error) = result {
        log_line(&format!("source changed: nao consegui ativar: {error}"));
    }
}

#[cfg(windows)]
fn hook_fullscreen(webview: &WebView, tab_id: u64, proxy: EventLoopProxy<UserEvent>) {
    use webview2_com::ContainsFullScreenElementChangedEventHandler;
    let core = webview.webview().clone();
    let result = unsafe {
        let mut token = 0i64;
        core.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    let mut contains = windows::core::BOOL(0);
                    if sender.ContainsFullScreenElement(&mut contains).is_ok() {
                        let _ = proxy.send_event(UserEvent::Fullscreen {
                            tab: tab_id,
                            on: contains.as_bool(),
                        });
                    }
                }
                Ok(())
            })),
            &mut token,
        )
    };
    if let Err(error) = result {
        log_line(&format!("tela cheia: nao consegui ativar: {error}"));
    }
}

#[cfg(not(windows))]
fn hook_fullscreen(_webview: &WebView, _tab_id: u64, _proxy: EventLoopProxy<UserEvent>) {}

#[cfg(not(windows))]
fn hook_source_changed(_webview: &WebView, _tab_id: u64, _proxy: EventLoopProxy<UserEvent>) {}

/// True only for http(s) URLs whose host is not localhost or a
/// private/reserved IP literal.


/// Stamp the Mark-of-the-Web so Windows SmartScreen/Defender treat
/// the file as downloaded from the internet.
fn mark_of_the_web(file: &Path) {
    #[cfg(windows)]
    {
        let ads = format!("{}:Zone.Identifier", file.display());
        let _ = std::fs::write(
            ads,
            "[ZoneTransfer]\r\nZoneId=3\r\n",
        );
    }
    #[cfg(not(windows))]
    let _ = file;
}

fn spawn_self(args: &[&str]) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(args).spawn();
    }
}

#[cfg(windows)]
fn clear_browsing_data(chrome: &WebView) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Profile2, ICoreWebView2_13,
        COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE,
        COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY,
        COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES,
        COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
    };
    use webview2_com::ClearBrowsingDataCompletedHandler;
    use windows::core::Interface;
    let result = (|| -> windows::core::Result<()> {
        unsafe {
            let profile = chrome
                .webview()
                .cast::<ICoreWebView2_13>()?
                .Profile()?
                .cast::<ICoreWebView2Profile2>()?;
            profile.ClearBrowsingData(
                COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES
                    | COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY
                    | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE
                    | COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE,
                &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))),
            )
        }
    })();
    if let Err(error) = result {
        log_line(&format!("limpar dados: {error}"));
    }
}

#[cfg(not(windows))]
fn clear_browsing_data(_chrome: &WebView) {}

/// Built-in ad/tracker blocker inside the engine: every network
/// request is checked against the embedded EasyList/EasyPrivacy
/// domain list and answered with an empty 403 when it matches, so
/// the ad never downloads. Toggleable live via the shared flag.

/// Report download progress (bytes received / total) from the engine
/// so the chrome can draw a progress bar. wry only exposes
/// started/completed, so this hooks the COM events directly.
#[cfg(windows)]
fn hook_download_progress(webview: &WebView, proxy: EventLoopProxy<UserEvent>) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_4;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED,
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED,
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN,
        COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
    };
    use webview2_com::{
        BytesReceivedChangedEventHandler, DownloadStartingEventHandler,
        StateChangedEventHandler,
    };
    use windows::core::{Interface, PWSTR};

    let result = (|| -> windows::core::Result<()> {
        unsafe {
            let core = webview.webview().cast::<ICoreWebView2_4>()?;
            let mut token = 0i64;
            core.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let operation = args.DownloadOperation()?;
                        let mut uri = PWSTR::null();
                        let uri = operation
                            .Uri(&mut uri)
                            .ok()
                            .map(|()| uri.to_string().unwrap_or_default())
                            .unwrap_or_default();
                        // Store .crx downloads have their own flow.
                        if core::is_chrome_store_crx_url(&uri) {
                            return Ok(());
                        }
                        let proxy_state = proxy.clone();
                        let mut state_token = 0i64;
                        let uri_state = uri.clone();
                        let _ = operation.add_StateChanged(
                            &StateChangedEventHandler::create(Box::new(move |sender, _| {
                                if let Some(operation) = sender {
                                    let mut state = COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED;
                                    let _ = operation.State(&mut state);
                                    if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                                        let mut reason =
                                            COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED;
                                        let _ = operation.InterruptReason(&mut reason);
                                        if reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED
                                            || reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED
                                            || reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN
                                        {
                                            mark_download_cancelled(&uri_state);
                                        }
                                        // A paused download keeps its row.
                                        let paused = reason
                                            == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED;
                                        if let Some(path) = download_path(&operation).filter(|_| !paused) {
                                            let _ = proxy_state
                                                .send_event(UserEvent::DownloadAborted(path));
                                        }
                                    }
                                }
                                Ok(())
                            })),
                            &mut state_token,
                        );
                        let proxy = proxy.clone();
                        let mut token = 0i64;
                        let mut last_sent: Option<std::time::Instant> = None;
                        let _ = operation.add_BytesReceivedChanged(
                            &BytesReceivedChangedEventHandler::create(Box::new(
                                move |sender, _| {
                                    if let Some(operation) = sender {
                                        let mut received = 0i64;
                                        let mut total = 0i64;
                                        let _ = operation.BytesReceived(&mut received);
                                        let _ = operation.TotalBytesToReceive(&mut total);
                                        // This fires for every chunk: at most
                                        // ~6 updates/s reach the event loop.
                                        let due = last_sent.map_or(true, |t| {
                                            t.elapsed().as_millis() >= 150
                                        });
                                        if due || received == total {
                                            if let Some(name) = download_path(&operation)
                                                .and_then(|p| {
                                                    p.file_name()
                                                        .map(|n| n.to_string_lossy().into_owned())
                                                })
                                            {
                                                last_sent = Some(std::time::Instant::now());
                                                let _ = proxy.send_event(
                                                    UserEvent::DownloadProgress {
                                                        name,
                                                        received,
                                                        total,
                                                    },
                                                );
                                            }
                                        }
                                    }
                                    Ok(())
                                },
                            )),
                            &mut token,
                        );
                    }
                    Ok(())
                })),
                &mut token,
            )
        }
    })();
    if let Err(error) = result {
        log_line(&format!("downloads: progresso indisponivel: {error}"));
    }
}

/// Engine-level mute: also covers media created after page load,
/// Web Audio and iframes.
#[cfg(windows)]
fn set_muted(webview: &WebView, muted: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
    use windows::core::Interface;
    let result = (|| -> windows::core::Result<()> {
        unsafe { webview.webview().cast::<ICoreWebView2_8>()?.SetIsMuted(muted) }
    })();
    if let Err(error) = result {
        log_line(&format!("silenciar guia: {error}"));
    }
}

#[cfg(not(windows))]
fn set_muted(_webview: &WebView, _muted: bool) {}

#[cfg(windows)]
fn tab_playing_audio(webview: &WebView) -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
    use windows::core::Interface;
    let mut value = windows::core::BOOL(0);
    let result = (|| -> windows::core::Result<()> {
        unsafe {
            webview.webview().cast::<ICoreWebView2_8>()?
                .IsDocumentPlayingAudio(&mut value)
        }
    })();
    result.is_ok() && value.as_bool()
}

/// Ask the engine to suspend a hidden tab; `done` receives whether
/// it actually suspended (the engine may refuse, e.g. DevTools open).
#[cfg(windows)]
fn try_suspend_tab(webview: &WebView, done: impl FnOnce(bool) + Send + 'static) -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use webview2_com::TrySuspendCompletedHandler;
    use windows::core::Interface;
    let handler = TrySuspendCompletedHandler::create(Box::new(move |result, ok| {
        done(result.is_ok() && ok);
        Ok(())
    }));
    let result = (|| -> windows::core::Result<()> {
        unsafe { webview.webview().cast::<ICoreWebView2_3>()?.TrySuspend(&handler) }
    })();
    if let Err(error) = result {
        log_line(&format!("suspender guia oculta: {error}"));
        return false;
    }
    true
}

/// Destination file of an engine download.
#[cfg(windows)]
fn download_path(
    operation: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation,
) -> Option<PathBuf> {
    let mut raw = windows::core::PWSTR::null();
    unsafe {
        operation.ResultFilePath(&mut raw).ok()?;
        raw.to_string().ok().map(PathBuf::from)
    }
}

/// Turn on the engine's password vault for this webview: saved logins
/// are kept in the Muse Browser profile on this PC and autofilled on
/// return visits.
#[cfg(windows)]
fn enable_passwords(webview: &WebView, enabled: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings4;
    use windows::core::Interface;
    let result = (|| -> windows::core::Result<()> {
        unsafe {
            let settings = webview
                .webview()
                .Settings()?
                .cast::<ICoreWebView2Settings4>()?;
            settings.SetIsPasswordAutosaveEnabled(enabled)?;
            settings.SetIsGeneralAutofillEnabled(enabled)
        }
    })();
    if let Err(error) = result {
        log_line(&format!("senhas: nao consegui ativar o cofre: {error}"));
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "panic sem mensagem".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "local desconhecido".to_string());
        log_line(&format!("PANIC: {msg} em {loc}"));
    }));
}

fn main() {
    install_panic_hook();
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    if cli_args.iter().any(|a| a == "--relancar-apos-atualizacao") {
        update::relaunch_helper();
        return;
    }
    let incognito = cli_args.iter().any(|a| a == "--anonimo");
    if incognito {
        LOG_SILENCED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    log_line(&format!("Muse Browser {} iniciado", env!("CARGO_PKG_VERSION")));
    if !incognito {
        update::cleanup_after_update();
    }
    // Sweep leftover incognito profiles from crashed runs, off the
    // startup path.
    std::thread::spawn(sweep_incognito_profiles);
    let extra_window = incognito || cli_args.iter().any(|a| a == "--nova-janela");
    if !extra_window && !claim_single_instance() {
        // Forward the URL to the running instance instead of just
        // complaining: it polls this file and opens a new tab.
        let url = cli_args
            .iter()
            .find(|a| !a.starts_with("--"))
            .map(|arg| core::normalize_address(arg))
            .unwrap_or_else(|| core::HOME_URL.to_string());
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let dir = PathBuf::from(appdata).join("MuseBrowser");
            let _ = std::fs::create_dir_all(&dir);
            let tmp = dir.join(format!("abrir-{}.tmp", std::process::id()));
            if std::fs::write(&tmp, url).is_ok() {
                let _ = std::fs::rename(&tmp, dir.join("abrir.txt"));
            }
        }
        log_line("segunda instancia: repassou a URL para a janela aberta e saiu (nao e fechamento)");
        return;
    }

    let data_dir = if incognito {
        std::env::temp_dir().join(format!(
            "MuseBrowserAnonimo-{}",
            std::process::id()
        ))
    } else {
        app_data_dir()
    };
    let profile_dir = data_dir.join("Perfil");
    let _ = std::fs::create_dir_all(&profile_dir);
    let store_path = data_dir.join("dados.json");
    let extensions_dir = data_dir.join("Extensoes");
    let _ = std::fs::create_dir_all(&extensions_dir);
    // Legacy: downloads used to live inside the extensions folder,
    // where the loader could trip over them.
    let _ = std::fs::remove_dir_all(extensions_dir.join(".downloads"));
    for extension in ext::scan_extensions(&extensions_dir) {
        log_line(&format!(
            "extensao presente na inicializacao: {} v{} id={}",
            extension.name, extension.version, extension.id
        ));
    }
    let store: Store = match std::fs::read_to_string(&store_path) {
        Ok(json) => match serde_json::from_str(&json) {
            Ok(store) => store,
            Err(_) => {
                let _ = std::fs::copy(
                    &store_path,
                    store_path.with_extension("json.corrompido"),
                );
                Store::default()
            }
        },
        Err(_) => Store::default(),
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = match WindowBuilder::new()
        .with_title("Muse Browser")
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(640.0, 420.0))
        .build(&event_loop)
    {
        Ok(window) => window,
        Err(error) => {
            message_box(
                "Muse Browser",
                &format!("Não consegui abrir a janela do navegador.\n\n{error}"),
            );
            return;
        }
    };
    window.set_maximized(true);

    let mut context = WebContext::new(Some(profile_dir));

    let proxy_chrome = proxy.clone();
    let proxy_ready = proxy.clone();
    let chrome_builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(ui::CHROME_HTML.replace("{VERSION}", env!("CARGO_PKG_VERSION")))
        .with_bounds(Rect::default())
        .with_ipc_handler(move |request| {
            let _ = proxy_chrome.send_event(UserEvent::Chrome(request.body().clone()));
        })
        .with_navigation_handler(|url| {
            let lower = url.to_ascii_lowercase();
            lower.starts_with("about:") || lower.starts_with("data:")
        })
        .with_on_page_load_handler(move |event, _url| {
            if matches!(event, PageLoadEvent::Finished) {
                let _ = proxy_ready.send_event(UserEvent::ChromeReady);
            }
        });
    #[cfg(windows)]
    let chrome_builder = chrome_builder
        // Must match the tabs' environment options exactly, or
        // WebView2 refuses to start (0x8007139F invalid state).
        .with_browser_extensions_enabled(true)
        .with_extensions_path(extensions_dir.clone())
        .with_additional_browser_args("--disable-features=msWebOOUI");
    let chrome = match chrome_builder.build_as_child(&window)
    {
        Ok(chrome) => chrome,
        Err(error) => {
            message_box(
                "Muse Browser",
                &format!(
                    "Não consegui iniciar o motor Chromium (WebView2).\n\n\
                     Ele já vem no Windows 11. Se o seu Windows for mais antigo, \
                     instale o \"Microsoft Edge WebView2 Runtime\" no site da Microsoft \
                     e abra o Muse Browser de novo.\n\nDetalhe: {error}"
                ),
            );
            return;
        }
    };

    let mut browser = Browser {
        window,
        context,
        chrome,
        proxy,
        tabs: Vec::new(),
        active: 0,
        next_id: 1,
        panel_height: 0.0,
        toast_height: 0.0,
        downloads_height: 0.0,
        downloads: store
            .downloads
            .iter()
            .map(|d| DownloadInfo {
                name: d.name.clone(),
                received: 0,
                total: 0,
                done: true,
                path: d.path.clone(),
            })
            .collect(),
        incognito,
        read_only_store: extra_window && !incognito,
        pending_extension: None,
        last_state_json: std::cell::RefCell::new(String::new()),
        last_state_sig: std::cell::RefCell::new(0),
        sent_slice_sigs: std::cell::RefCell::new([0; 4]),
        pending_slice_sigs: std::cell::RefCell::new([0; 4]),
        last_layout: std::cell::RefCell::new(None),
        last_push: std::cell::RefCell::new(None),
        last_store_json: std::cell::RefCell::new(String::new()),
        fullscreen: false,
        fullscreen_by_user: false,
        restoring: false,
        suppress_session: false,
        push_pending: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        chrome_revealed: false,
        store,
        store_path,
        store_tx: spawn_store_writer(),
        extensions: ext::scan_extensions(&extensions_dir),
        extensions_dir,
        spare: None,
        close_requested: false,
        close_reason: String::new(),
        update_status: String::new(),
        update_ready: None,
        #[cfg(windows)]
        spare_slot: SpareSlot::default(),
        closed_urls: Vec::new(),
    };

    // Restore the previous session's tabs, then any start address
    // given on the command line (MuseBrowser.exe youtube.com).
    let arg_start = cli_args
        .iter()
        .find(|a| !a.starts_with("--"))
        .map(|arg| core::normalize_address(arg));
    let mut restored = 0usize;
    if !incognito {
        // Pinned tabs always come back (Chrome behavior); regular tabs
        // only when "restore tabs on open" is on.
        let session = browser.store.session.clone();
        let pinned = browser.store.session_pinned.clone();
        let session_active = browser.store.session_active;
        let mut active_restored: Option<usize> = None;
        browser.restoring = true;
        let restore_started = std::time::Instant::now();
        for (index, url) in session.iter().enumerate() {
            let is_pinned = pinned.get(index).copied().unwrap_or(false);
            if !is_pinned && !browser.store.restore_tabs {
                continue;
            }
            let lazy = index != session_active && url != core::HOME_URL;
            // build_tab only: layout/push/focus happen once, below.
            let built = browser.build_tab(if lazy { "about:blank" } else { url });
            if let Ok(tab) = built {
                browser.tabs.push(tab);
                if lazy {
                    if let Some(tab) = browser.tabs.last_mut() {
                        tab.url = url.clone();
                        tab.title = core::host_of(url);
                        tab.pending_url = Some(url.clone());
                        tab.loading = false;
                        if let Ok(mut origin) = tab.origin.lock() {
                            *origin = url.clone();
                        }
                    }
                }
                if is_pinned {
                    if let Some(tab) = browser.tabs.last_mut() {
                        tab.pinned = true;
                    }
                }
                if index == session_active {
                    active_restored = Some(restored);
                }
                restored += 1;
            }
        }
        browser.restoring = false;
        if restored > 0 { log_line(&format!("sessao restaurada: {restored} guias em {}ms (preguicosas so carregam ao abrir)", restore_started.elapsed().as_millis())); }
        if restored > 0 && arg_start.is_none() {
            browser.activate(active_restored.unwrap_or(restored - 1));
        } else if restored > 0 {
            browser.activate(restored - 1);
        }
        browser.push_state();
    }
    let start = arg_start.unwrap_or_else(|| core::HOME_URL.to_string());
    if restored == 0 || start != core::HOME_URL {
        if let Err(error) = browser.create_tab(&start, start == core::HOME_URL) {
        message_box(
            "Muse Browser",
            &format!(
                "Não consegui iniciar o motor Chromium (WebView2) v{VERSION}.\n\n\
                 Instale o \"Microsoft Edge WebView2 Runtime\" no site da Microsoft \
                 e tente de novo.\n\nDetalhe: {error}"
            ),
        );
            return;
        }
    }
    browser.note_visibility();
    browser.create_spare();
    {
        // Periodic check for hidden-tab suspension (cheap: one
        // event every 15s, handler exits fast when nothing qualifies).
        let proxy = browser.proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            if proxy.send_event(UserEvent::SuspendCheck).is_err() {
                break;
            }
        });
    }
    if !extra_window {
        let proxy = browser.proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            if let Some(appdata) = std::env::var_os("APPDATA") {
                let file = PathBuf::from(appdata).join("MuseBrowser").join("abrir.txt");
                // Ignore stale handoffs (main instance died before
                // polling): never open an old URL out of nowhere.
                let Ok(modified) = std::fs::metadata(&file).and_then(|m| m.modified()) else {
                    continue;
                };
                let fresh = modified
                    .elapsed()
                    .map(|age| age.as_secs() <= 60)
                    .unwrap_or(false);
                if !fresh {
                    let _ = std::fs::remove_file(&file);
                } else if let Ok(url) = std::fs::read_to_string(&file) {
                    let _ = std::fs::remove_file(&file);
                    let url = url.trim().to_string();
                    if !url.is_empty() {
                        let _ = proxy.send_event(UserEvent::OpenUrl(url));
                    }
                }
            }
        });
    }
    browser.layout();
    browser.push_state();
    if !extra_window {
        update::spawn_auto_checks(browser.proxy.clone());
    }

    event_loop.run(move |event, _target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(user_event) => {
                browser.handle_event(user_event);
                if browser.close_requested {
                    log_line(&format!("encerrando: {}", if browser.close_reason.is_empty() { "close_requested".to_string() } else { browser.close_reason.clone() }));
                    browser.shutdown();
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => {
                    log_line("encerrando: CloseRequested do sistema (Alt+F4/barra de tarefas)");
                    browser.shutdown();
                    *control_flow = ControlFlow::Exit;
                }
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    browser.layout();
                }
                _ => {}
            },
            Event::LoopDestroyed => browser.save_store(),
            _ => {}
        }
    });
}


fn sweep_incognito_profiles() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    let own = format!("MuseBrowserAnonimo-{}", std::process::id());
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("MuseBrowserAnonimo-") || name == own {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().map(|a| a.as_secs() > 3600).unwrap_or(false))
            .unwrap_or(false);
        if !stale {
            continue;
        }
        // Windows refuses to rename a folder with open files, so a
        // live profile (older than 1h) is left untouched.
        let trash = entry.path().with_file_name(format!("{name}-lixo"));
        if std::fs::rename(entry.path(), &trash).is_ok() {
            let _ = std::fs::remove_dir_all(trash);
        }
    }
}

/// The user's Downloads folder (created on demand by callers).
fn user_downloads_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.is_empty() {
            return PathBuf::from(profile).join("Downloads");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join("Downloads");
        }
    }
    std::env::temp_dir().join("MuseBrowser-Downloads")
}

/// `dir/name`, or `dir/name (1).ext`, `dir/name (2).ext`, ... when taken.
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate).is_ok() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_string();
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for n in 1..1000 {
        let candidate = dir.join(format!("{stem} ({n}){extension}"));
        if std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate).is_ok() {
            return candidate;
        }
    }
    dir.join(format!("{stem} ({}){extension}", std::process::id()))
}


static LOG_SILENCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Append a line to %APPDATA%\MuseBrowser\log.txt (best effort).
/// Silenced in incognito so its URLs never reach the normal log, and
/// rotated so it cannot grow without bound.

pub(crate) fn log_line(message: &str) {
    let message = &redact_urls(message);
    use std::io::Write;
    if LOG_SILENCED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let dir = app_data_dir();
    let path = dir.join("log.txt");
    // Directory creation + rotation check only every 100 lines:
    // log_line sits on navigation/download paths.
    static LOG_CALLS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    if LOG_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 100 == 0 {
        let _ = std::fs::create_dir_all(&dir);
        if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > 1024 * 1024 {
            let _ = std::fs::rename(&path, dir.join("log.txt.old"));
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{message}");
    }
}


/// Fetch `url` into `file` via curl, PowerShell (TLS 1.2) or ureq.
fn fetch_to_file(url: &str, file: &Path) -> bool {
    // ureq only (no curl/PowerShell shell interpolation), redirects
    // followed manually so every hop is re-validated against SSRF.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(30)))
        // Body limit is generous: large files take more than 2 min.
        .timeout_recv_body(Some(std::time::Duration::from_secs(3600)))
        .max_redirects(0)
        .build()
        .into();
    let mut current = url.to_string();
    for _ in 0..=5 {
        if !is_public_http_url(&current) {
            return false;
        }
        let mut response = match agent
            .get(&current)
            .header("User-Agent", "Mozilla/5.0")
            .call()
        {
            Ok(response) => response,
            Err(_) => return false,
        };
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            let Some(location) = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
            else {
                return false;
            };
            current = resolve_redirect(&current, location);
            continue;
        }
        if status != 200 {
            return false;
        }
        use std::io::Read;
        let mut reader = response.body_mut().as_reader();
        let mut out = match std::fs::File::create(file) {
            Ok(out) => out,
            Err(_) => return false,
        };
        let copied = std::io::copy(&mut reader.by_ref().take(512 * 1024 * 1024 + 1), &mut out);
        return match copied {
            Ok(n) if n <= 512 * 1024 * 1024 => true,
            _ => {
                let _ = std::fs::remove_file(file);
                false
            }
        };
    }
    false
}

fn spawn_store_writer(
) -> std::sync::mpsc::Sender<(PathBuf, String, Option<std::sync::mpsc::Sender<()>>)> {
    let (tx, rx) =
        std::sync::mpsc::channel::<(PathBuf, String, Option<std::sync::mpsc::Sender<()>>)>();
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            // Coalesce a burst: only the newest snapshot hits the disk.
            let mut latest = None;
            let mut acks = Vec::new();
            for (path, json, ack) in std::iter::once(first).chain(rx.try_iter()) {
                if !json.is_empty() {
                    latest = Some((path, json));
                }
                acks.extend(ack);
            }
            if let Some((store_path, json)) = latest {
                let tmp = store_path.with_extension("json.tmp");
                if std::fs::write(&tmp, json).is_ok() {
                    let _ = std::fs::rename(&tmp, &store_path);
                }
            }
            for ack in acks {
                let _ = ack.send(());
            }
        }
    });
    tx
}


