mod client;
mod menu;
mod render;
mod theme;

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, exit};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::platform::unix::WindowExtUnix;
use tao::window::{Window, WindowBuilder, WindowId};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix};
use wry::http::{Request, Response, header::CONTENT_TYPE};

const ORIGIN: &str = "mdv://localhost";
/// Only our bundled scripts may run; raw HTML in markdown can't execute anything.
const CSP: &str = "default-src 'none'; script-src mdv://localhost/_mdv/; style-src mdv: 'unsafe-inline'; \
                   img-src * data: mdv:; font-src mdv: data:";
const PATH_SET: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'%').add(b'<').add(b'>').add(b'?').add(b'`');

enum Ev {
    /// Open a document (from a client). The stream is set when the client wants a reply once loaded.
    Open(PathBuf, String, Option<UnixStream>),
    /// Command from app.js (keys) for one window. Same names as the menu ids.
    Cmd(WindowId, String),
    /// Menu click: applies to the focused window.
    Menu(String),
    /// Something in a watched directory changed.
    Changed(Vec<PathBuf>),
    /// A page finished loading in a window (open, link click, back/forward).
    Loaded(WindowId, String),
    /// Off-thread render finished: (window, generation, doc, html).
    Rendered(WindowId, u64, PathBuf, String),
}

/// Set when mdv itself disabled the DMABUF renderer, so children (xdg-open → browser) don't inherit it.
static DMABUF_OVERRIDE: AtomicBool = AtomicBool::new(false);
/// Quiet period before re-rendering: in-place saves arrive as a burst of 8 KB writes.
const DEBOUNCE: Duration = Duration::from_millis(60);
/// Pre-warmed hidden window's page: WebKit process up, CSS parsed, same origin as documents.
const SPARE_URL: &str = "mdv://localhost/_mdv/spare";
/// With no windows open for this long the server exits; the next `mdv` cold-starts it (~330 ms).
/// `MDV_IDLE_SECS` overrides it (0 = never exit).
const IDLE: Duration = Duration::from_secs(10 * 60);

fn main() {
    server()
}

/// Shared with protocol handlers (worker threads).
#[derive(Clone)]
struct Shared {
    css: Arc<Mutex<String>>,
    outline: Arc<Mutex<String>>,
    /// Documents served truncated (big files); the window renders the rest right after first paint.
    partial: Arc<Mutex<HashSet<PathBuf>>>,
}

struct Win {
    webview: WebView, // before `window`: dropped first
    window: Window,
    doc: Option<PathBuf>,
    zoom: f64,
    generation: u64,
    reload_at: Option<Instant>,
    ack: Option<UnixStream>,
    /// Spare only: its shell page (CSS + app.js) has loaded, so documents can be injected without navigating.
    ready: bool,
}

struct App {
    /// One WebKit context for every window: one network process total instead of one per window (~50 MB each).
    ctx: wry::WebContext,
    proxy: EventLoopProxy<Ev>,
    menu: muda::Menu,
    tmenu: menu::ThemeMenu,
    shared: Shared,
    bg: (u8, u8, u8),
    wins: HashMap<WindowId, Win>,
    spare: Option<Win>,
    focused: Option<WindowId>,
    theme_key: String,
    theme_name: String,
    themes: Vec<(String, Option<PathBuf>)>, // filled after first paint
    favs: Vec<String>,
    watcher: notify::RecommendedWatcher,
    watched: HashSet<PathBuf>,
    /// Debounced theme-folder rescan (copying a scheme collection is a burst of events).
    rescan_at: Option<Instant>,
}

fn server() {
    let sock = client::socket_path();
    if UnixStream::connect(&sock).is_ok() {
        return; // another server is alive
    }
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).unwrap_or_else(|e| {
        eprintln!("mdv: bind {}: {e}", sock.display());
        exit(1)
    });
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // ponytail: ~80-110ms faster first paint on GNOME/Wayland, but ~1.8x CPU while compositing
        // (scroll/animation). Worth it for a viewer; set WEBKIT_DISABLE_DMABUF_RENDERER=0 to opt out.
        // Safe: no other threads exist yet.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
        DMABUF_OVERRIDE.store(true, Ordering::Relaxed);
    }

    let t = theme::startup();
    let event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let p = Mutex::new(proxy.clone());
    muda::MenuEvent::set_event_handler(Some(Arc::new(move |e: muda::MenuEvent| {
        let _ = p.lock().unwrap().send_event(Ev::Menu(e.id.0));
    })));
    // Watch parent dirs: editors (neovim included) often save via rename, which a file watch would lose.
    let p = proxy.clone();
    let watcher = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        if let Ok(e) = r
            && !e.kind.is_access()
        {
            let _ = p.send_event(Ev::Changed(e.paths));
        }
    })
    .expect("watcher");

    let (menu, tmenu) = menu::build();
    let mut app = App {
        ctx: wry::WebContext::new(None),
        proxy,
        menu,
        tmenu,
        shared: Shared {
            css: Arc::new(Mutex::new(theme::css(&t))),
            outline: Arc::new(Mutex::new(theme::setting("outline").unwrap_or_default())),
            partial: Default::default(),
        },
        bg: rgb(&t.base[0]),
        wins: HashMap::new(),
        spare: None,
        focused: None,
        theme_key: theme::setting("theme").unwrap_or_else(|| "catppuccin-mocha".into()),
        theme_name: t.name,
        themes: Vec::new(),
        favs: match theme::setting("favorites") {
            Some(f) => f.lines().map(String::from).collect(),
            None => vec!["catppuccin-mocha".into(), "catppuccin-latte".into()],
        },
        watcher,
        watched: HashSet::new(),
        rescan_at: None,
    };
    // Cold start by a client: it's already connected (GTK init took ~100 ms), so its document becomes the first
    // window directly instead of a spare that would have to navigate away. Autostart: just warm a spare.
    let _ = listener.set_nonblocking(true);
    match listener.accept().ok().and_then(|(s, _)| read_msg(s)) {
        Some((path, token, ack)) => app.open(&event_loop, path, &token, ack),
        None => app.spare = Some(app.new_win(&event_loop, SPARE_URL)),
    }
    let _ = listener.set_nonblocking(false);
    let p = app.proxy.clone();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            if let Some((path, token, ack)) = read_msg(s) {
                let _ = p.send_event(Ev::Open(path, token, ack));
            }
        }
    });

    let idle = std::env::var("MDV_IDLE_SECS").ok().and_then(|s| s.parse().ok()).map_or(IDLE, Duration::from_secs);
    let mut idle_at: Option<Instant> = None;
    let mut armed: Option<Instant> = None;
    event_loop.run(move |event, target, flow| {
        match event {
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. } => app.close(window_id),
            Event::WindowEvent { window_id, event: WindowEvent::Focused(true), .. } => app.focused = Some(window_id),
            Event::UserEvent(Ev::Open(path, token, ack)) => app.open(target, path, &token, ack),
            Event::UserEvent(Ev::Cmd(w, c)) if c == "painted" => app.painted(target, w),
            Event::UserEvent(Ev::Cmd(w, c)) => app.cmd(w, &c),
            Event::UserEvent(Ev::Menu(c)) => {
                if let Some(w) = app.focused {
                    app.cmd(w, &c)
                }
            }
            Event::UserEvent(Ev::Changed(paths)) => {
                let tdir = theme::config_dir().join("themes");
                if !app.themes.is_empty() && paths.iter().any(|p| p.starts_with(&tdir)) {
                    app.rescan_at = Some(Instant::now() + Duration::from_millis(300));
                }
                for w in app.wins.values_mut() {
                    if w.doc.as_ref().is_some_and(|d| paths.contains(d)) {
                        w.reload_at = Some(Instant::now() + DEBOUNCE);
                    }
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                let now = Instant::now();
                if app.wins.is_empty() && idle_at.is_some_and(|t| t <= now) {
                    // ponytail: a client connecting in this instant loses its open (retry works); fix with
                    // a "closing" reply on the socket if that ever bites.
                    let _ = std::fs::remove_file(&sock);
                    exit(0)
                }
                if app.rescan_at.is_some_and(|t| t <= now) {
                    app.rescan_at = None;
                    app.rescan();
                }
                let due: Vec<WindowId> =
                    app.wins.iter().filter(|(_, w)| w.reload_at.is_some_and(|t| t <= now)).map(|(id, _)| *id).collect();
                for id in due {
                    app.wins.get_mut(&id).unwrap().reload_at = None;
                    app.reload(id);
                }
            }
            Event::UserEvent(Ev::Rendered(id, g, p, html)) => {
                // Drop stale results: a newer save or another document superseded this render.
                if let Some(w) = app.wins.get(&id)
                    && g == w.generation
                    && w.doc.as_ref() == Some(&p)
                {
                    let _ = w.webview.evaluate_script(&format!("mdv.update({})", js_str(&html)));
                }
            }
            Event::UserEvent(Ev::Loaded(id, url)) => app.loaded(target, id, &url),
            _ => {}
        }
        idle_at = match app.wins.is_empty() && !idle.is_zero() {
            true => idle_at.or(Some(Instant::now() + idle)),
            false => None,
        };
        let next = app.wins.values().filter_map(|w| w.reload_at).chain(idle_at).chain(app.rescan_at).min();
        // tao's GTK loop never arms a timer for WaitUntil (it blocks in gtk::main_iteration until some event),
        // so wake it ourselves; a stale timer just causes one spurious wakeup.
        if let Some(t) = next.filter(|_| next != armed) {
            gtk::glib::timeout_add_local_once(t.saturating_duration_since(Instant::now()), || ());
        }
        armed = next;
        *flow = next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
    });
}

/// One client message → (path, activation token, reply stream if the client waits for "loaded").
fn read_msg(mut s: UnixStream) -> Option<(PathBuf, String, Option<UnixStream>)> {
    let _ = s.set_nonblocking(false);
    let mut msg = Vec::new();
    s.read_to_end(&mut msg).ok()?;
    let (bench, path, token) = client::parse(&msg)?;
    Some((path, token, bench.then_some(s)))
}

impl App {
    /// A hidden window with a live webview on `url` (SPARE_URL for a spare); `open` shows it.
    fn new_win(&mut self, target: &EventLoopWindowTarget<Ev>, url: &str) -> Win {
        let window = WindowBuilder::new()
            .with_title("mdv")
            .with_inner_size(LogicalSize::new(960, 1080))
            .with_visible(false)
            .build(target)
            .expect("window");
        self.menu.init_for_gtk_window(window.gtk_window(), window.default_vbox()).expect("menu");
        let id = window.id();
        let (sh, ipc, loaded) = (self.shared.clone(), self.proxy.clone(), self.proxy.clone());
        let bg = self.bg;
        let first = !self.ctx.is_custom_protocol_registered("mdv");
        let mut b = WebViewBuilder::new_with_web_context(&mut self.ctx)
            .with_background_color((bg.0, bg.1, bg.2, 255))
            .with_devtools(cfg!(debug_assertions));
        if first {
            // Registered once on the shared context, then serves every window (it only reads `Shared`).
            // Off the UI thread: rendering big docs and reading images must not freeze the window.
            b = b.with_asynchronous_custom_protocol("mdv".into(), move |_, req, responder| {
                let sh = sh.clone();
                std::thread::spawn(move || responder.respond(serve(&req, &sh)));
            });
        }
        let webview = b
            .with_ipc_handler(move |req: Request<String>| {
                let _ = ipc.send_event(Ev::Cmd(id, req.into_body()));
            })
            .with_navigation_handler(|url| navigate(&url))
            .with_on_page_load_handler(move |e, url| {
                if matches!(e, wry::PageLoadEvent::Finished) {
                    let _ = loaded.send_event(Ev::Loaded(id, url));
                }
            })
            .with_url(url)
            .build_gtk(window.default_vbox().unwrap())
            .expect("webview");
        Win { webview, window, doc: None, zoom: 1.0, generation: 0, reload_at: None, ack: None, ready: false }
    }

    fn open(&mut self, target: &EventLoopWindowTarget<Ev>, path: PathBuf, token: &str, ack: Option<UnixStream>) {
        let url = doc_url(&path);
        let mut partial = false;
        let mut w = match self.spare.take() {
            Some(w) if w.ready => {
                // Fast path: no navigation. Render here (≤32 KB prefix: a few ms) and swap it into the warm shell.
                let (html, p) = first_render(&path);
                partial = p;
                let _ = w.webview.evaluate_script(&format!("mdv.show({},{})", js_str(&url), js_str(&html)));
                w
            }
            Some(w) => {
                let _ = w.webview.load_url(&url);
                w
            }
            None => self.new_win(target, &url),
        };
        w.window.set_title(&title(&path, &self.theme_name));
        w.doc = Some(path);
        w.ack = ack;
        if !token.is_empty() {
            gtk::prelude::GtkWindowExt::set_startup_id(w.window.gtk_window(), token);
        }
        w.window.set_visible(true);
        w.window.set_focus();
        let id = w.window.id();
        self.wins.insert(id, w);
        self.focused = Some(id);
        self.rewatch();
        if partial {
            self.reload(id);
        }
    }

    fn loaded(&mut self, target: &EventLoopWindowTarget<Ev>, id: WindowId, url: &str) {
        if let Some(s) = self.spare.as_mut().filter(|s| s.window.id() == id) {
            s.ready = url == SPARE_URL;
            return;
        }
        let Some(w) = self.wins.get_mut(&id) else { return };
        let Some(p) = url_path(url) else { return };
        w.window.set_title(&title(&p, &self.theme_name));
        let partial = self.shared.partial.lock().unwrap().remove(&p);
        w.doc = Some(p);
        if partial {
            self.reload(id);
        }
        self.rewatch();
        self.painted(target, id);
    }

    /// After a document's first paint: answer a waiting client, then do deferred work (theme menus, next spare).
    fn painted(&mut self, target: &EventLoopWindowTarget<Ev>, id: WindowId) {
        if let Some(mut s) = self.wins.get_mut(&id).and_then(|w| w.ack.take()) {
            let _ = s.write_all(b"k");
        }
        if self.themes.is_empty() {
            self.rescan();
            // Pick up themes added while running (copied in, git pull in a schemes checkout).
            // ponytail: a document open directly in the themes folder makes rewatch unwatch it; reopen fixes.
            use notify::Watcher;
            let tdir = theme::config_dir().join("themes");
            let _ = std::fs::create_dir_all(&tdir);
            let _ = self.watcher.watch(&tdir, notify::RecursiveMode::Recursive);
        }
        if self.spare.is_none() {
            self.spare = Some(self.new_win(target, SPARE_URL));
        }
    }

    fn close(&mut self, id: WindowId) {
        self.wins.remove(&id);
        if self.focused == Some(id) {
            self.focused = self.wins.keys().next().copied();
        }
        self.rewatch();
    }

    fn rewatch(&mut self) {
        use notify::Watcher;
        let want: HashSet<PathBuf> =
            self.wins.values().filter_map(|w| Some(w.doc.as_ref()?.parent()?.to_path_buf())).collect();
        for d in self.watched.difference(&want) {
            let _ = self.watcher.unwatch(d);
        }
        for d in want.difference(&self.watched) {
            let _ = self.watcher.watch(d, notify::RecursiveMode::NonRecursive);
        }
        self.watched = want;
    }

    fn reload(&mut self, id: WindowId) {
        let Some(w) = self.wins.get_mut(&id) else { return };
        let Some(p) = w.doc.clone() else { return };
        w.generation += 1;
        let (g, tx) = (w.generation, self.proxy.clone());
        std::thread::spawn(move || {
            if let Ok(md) = std::fs::read_to_string(&p) {
                let html = render::to_html(&md);
                let _ = tx.send_event(Ev::Rendered(id, g, p, html));
            }
        });
    }

    fn rescan(&mut self) {
        self.themes = theme::list();
        self.tmenu.fill_all(&self.themes, &self.theme_key);
        self.tmenu.set_favorites(&favorites(&self.themes, &self.favs), &self.theme_key);
        self.tmenu.check(&self.theme_key, self.favs.contains(&self.theme_key));
    }

    fn save_favs(&mut self) {
        theme::set_setting("favorites", &self.favs.join("\n"));
        self.tmenu.set_favorites(&favorites(&self.themes, &self.favs), &self.theme_key);
    }

    fn cmd(&mut self, id: WindowId, cmd: &str) {
        if self.themes.is_empty() && (cmd.starts_with("theme") || cmd.starts_with("fav") || cmd == "import") {
            self.rescan();
        }
        let Some(w) = self.wins.get_mut(&id) else { return };
        let target: Option<usize> = match cmd {
            "quit" => return self.close(id),
            "reload" => return self.reload(id),
            "open" => {
                let md = ["*.md", "*.markdown", "*.mdown", "*.mkd"];
                let dir = w.doc.as_ref().and_then(|d| d.parent());
                if let Some(p) = choose(w.window.gtk_window(), "Open Markdown", &md, false, dir).pop() {
                    let _ = w.webview.load_url(&doc_url(&p));
                }
                None
            }
            "back" => {
                let _ = w.webview.evaluate_script("history.back()");
                None
            }
            "forward" => {
                let _ = w.webview.evaluate_script("history.forward()");
                None
            }
            "zoom+" | "zoom-" | "zoom0" => {
                w.zoom = match cmd { "zoom+" => w.zoom * 1.1, "zoom-" => w.zoom / 1.1, _ => 1.0 };
                let _ = w.webview.zoom(w.zoom);
                None
            }
            "outline:side" | "outline:pin" => {
                let _ = w.webview.evaluate_script(&format!("mdv.outline({:?})", &cmd[8..]));
                None
            }
            c if c.starts_with("outline=") => {
                // From app.js; keep only class-name characters before it goes back into served HTML.
                let v: String = c[8..].chars().filter(|c| c.is_ascii_lowercase() || *c == '-' || *c == ' ').collect();
                theme::set_setting("outline", &v);
                *self.shared.outline.lock().unwrap() = v;
                None
            }
            "theme+" | "theme-" => {
                // t / T cycle through favourites (all themes if there are none).
                let mut ring: Vec<usize> = favorites(&self.themes, &self.favs).into_iter().map(|f| f.0).collect();
                if ring.is_empty() {
                    ring = (0..self.themes.len()).collect();
                }
                let pos = ring.iter().position(|&i| theme::key(&self.themes[i]) == self.theme_key);
                let step = if cmd == "theme+" { 1 } else { -1 };
                pos.map_or(ring.first().copied(), |p| Some(ring[(p as isize + step).rem_euclid(ring.len() as isize) as usize]))
            }
            "fav" => {
                match self.favs.iter().position(|k| *k == self.theme_key) {
                    Some(p) => drop(self.favs.remove(p)),
                    None => self.favs.push(self.theme_key.clone()),
                }
                self.save_favs();
                None
            }
            "import" => {
                let dir = theme::config_dir().join("themes");
                let mut imported = Vec::new();
                for src in choose(w.window.gtk_window(), "Import base16/base24 Themes", &["*.yaml", "*.yml"], true, None) {
                    let dst = dir.join(src.file_name().unwrap());
                    let ok = std::fs::read_to_string(&src).ok().and_then(|y| theme::parse(&y)).is_some();
                    if ok && std::fs::create_dir_all(&dir).is_ok() && (src == dst || std::fs::copy(&src, &dst).is_ok()) {
                        imported.push(dst.to_string_lossy().into_owned());
                    }
                }
                for k in &imported {
                    if !self.favs.contains(k) {
                        self.favs.push(k.clone());
                    }
                }
                self.rescan();
                self.save_favs();
                imported.first().and_then(|k| self.themes.iter().position(|e| theme::key(e) == *k))
            }
            "themes-dir" => {
                let dir = theme::config_dir().join("themes");
                let _ = std::fs::create_dir_all(&dir);
                xdg_open(dir.as_os_str());
                None
            }
            c => c.strip_prefix("theme:").or_else(|| c.strip_prefix("fav:")).and_then(|i| i.parse().ok()),
        };
        if let Some(i) = target {
            self.apply_theme(i);
        }
        if !self.themes.is_empty() {
            self.tmenu.check(&self.theme_key, self.favs.contains(&self.theme_key));
        }
    }

    /// Theme changes apply to every window (and the spare's background).
    fn apply_theme(&mut self, i: usize) {
        let Some(e) = self.themes.get(i) else { return };
        let Some(t) = theme::load(e) else { return };
        self.theme_key = theme::key(e);
        self.theme_name = t.name.clone();
        self.bg = rgb(&t.base[0]);
        theme::set_setting("theme", &self.theme_key);
        let css = theme::css(&t);
        let js = format!("mdv.theme({})", js_str(&css));
        *self.shared.css.lock().unwrap() = css;
        for w in self.wins.values() {
            let _ = w.webview.evaluate_script(&js);
            let _ = w.webview.set_background_color((self.bg.0, self.bg.1, self.bg.2, 255));
            if let Some(d) = &w.doc {
                w.window.set_title(&title(d, &self.theme_name));
            }
        }
        if let Some(s) = &mut self.spare {
            let _ = s.webview.set_background_color((self.bg.0, self.bg.1, self.bg.2, 255));
            s.ready = false;
            let _ = s.webview.load_url(SPARE_URL); // re-serve with the new theme css
        }
    }
}

fn title(doc: &Path, theme: &str) -> String {
    format!("{} — mdv · {theme}", doc.file_name().unwrap_or_default().to_string_lossy())
}

fn doc_url(p: &Path) -> String {
    format!("{ORIGIN}{}", utf8_percent_encode(&p.to_string_lossy(), PATH_SET))
}

/// Filesystem path of an mdv:// URL (fragment dropped).
fn url_path(url: &str) -> Option<PathBuf> {
    let rest = url.split('#').next()?.strip_prefix(ORIGIN)?;
    Some(PathBuf::from(percent_decode_str(rest).decode_utf8_lossy().as_ref()))
}

fn is_md(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("md" | "markdown" | "mdown" | "mkd"))
}

fn choose(parent: &gtk::ApplicationWindow, title: &str, patterns: &[&str], multiple: bool, dir: Option<&Path>) -> Vec<PathBuf> {
    use gtk::prelude::*;
    let d = gtk::FileChooserNative::new(Some(title), Some(parent), gtk::FileChooserAction::Open, Some("_Open"), Some("_Cancel"));
    let f = gtk::FileFilter::new();
    f.set_name(Some(&patterns.join(" ")));
    for p in patterns {
        f.add_pattern(p);
    }
    d.add_filter(f);
    d.set_select_multiple(multiple);
    if let Some(dir) = dir {
        let _ = d.set_current_folder(dir);
    }
    let r = if d.run() == gtk::ResponseType::Accept { d.filenames() } else { Vec::new() };
    d.destroy();
    r
}

/// Favourites that still exist: (index into themes, key, display name).
fn favorites(themes: &[(String, Option<PathBuf>)], favs: &[String]) -> Vec<(usize, String, String)> {
    favs.iter()
        .filter_map(|k| {
            let i = themes.iter().position(|e| theme::key(e) == *k)?;
            Some((i, k.clone(), theme::load(&themes[i])?.name))
        })
        .collect()
}

fn serve(req: &Request<Vec<u8>>, sh: &Shared) -> Response<Cow<'static, [u8]>> {
    let raw = req.uri().path();
    let (mime, body): (&str, Cow<'static, [u8]>) = match raw {
        "/_mdv/app.css" => ("text/css", Cow::Borrowed(include_bytes!("../assets/app.css"))),
        "/_mdv/app.js" => ("text/javascript", Cow::Borrowed(include_bytes!("../assets/app.js"))),
        "/_mdv/katex.js" => ("text/javascript", Cow::Borrowed(include_bytes!("../assets/vendor/katex.min.js"))),
        "/_mdv/spare" => ("text/html", Cow::Owned(page(sh, "").into_bytes())),
        "/_mdv/mermaid.js" => ("text/javascript", Cow::Borrowed(include_bytes!("../assets/vendor/mermaid.min.js"))),
        _ => {
            let p = PathBuf::from(percent_decode_str(raw).decode_utf8_lossy().as_ref());
            if is_md(&p) {
                let (html, partial) = first_render(&p);
                if partial {
                    sh.partial.lock().unwrap().insert(p.clone());
                }
                ("text/html", Cow::Owned(page(sh, &html).into_bytes()))
            } else {
                // Images referenced by the document. Only images: other files would be read whole into memory
                // (no Range support), and scripts can't run anyway (CSP).
                match image_mime(&p).and_then(|m| Some((m, std::fs::read(&p).ok()?))) {
                    Some((m, b)) => (m, Cow::Owned(b)),
                    None => return Response::builder().status(404).body(Cow::Borrowed(&[][..])).unwrap(),
                }
            }
        }
    };
    Response::builder().header(CONTENT_TYPE, mime).body(body).unwrap()
}

fn page(sh: &Shared, body: &str) -> String {
    format!(
        "<!doctype html><html class=\"{}\"><head><meta charset=utf-8>\
         <meta http-equiv=Content-Security-Policy content=\"{CSP}\">\
         <link rel=stylesheet href=/_mdv/app.css><style id=theme>{}</style></head>\
         <body><article id=doc>{body}</article><script src=/_mdv/app.js></script></body></html>",
        sh.outline.lock().unwrap(),
        sh.css.lock().unwrap(),
    )
}

/// HTML for first paint, and whether it's only a prefix (big file: the rest renders right after).
fn first_render(p: &Path) -> (String, bool) {
    let mut md = std::fs::read_to_string(p).unwrap_or_else(|e| format!("**mdv: cannot read file:** {e}"));
    let n = render::prefix_len(&md, 32 * 1024);
    if let Some(n) = n {
        md.truncate(n);
    }
    (render::to_html(&md), n.is_some())
}

/// Markdown links (and #anchors) navigate in place; everything else opens outside.
fn navigate(url: &str) -> bool {
    if url.starts_with("mdv://localhost/_mdv/") {
        return true;
    }
    match url_path(url) {
        Some(p) if is_md(&p) => true,
        Some(p) => xdg_open(p.as_os_str()),
        None => xdg_open(url.as_ref()),
    }
}

fn xdg_open(target: &std::ffi::OsStr) -> bool {
    let mut c = Command::new("xdg-open");
    if DMABUF_OVERRIDE.load(Ordering::Relaxed) {
        c.env_remove("WEBKIT_DISABLE_DMABUF_RENDERER");
    }
    let _ = c.arg(target).spawn();
    false
}

fn image_mime(p: &Path) -> Option<&'static str> {
    Some(match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        _ => return None,
    })
}

fn rgb(hex: &str) -> (u8, u8, u8) {
    let c = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
    (c(1), c(3), c(5))
}

/// JS string literal (JSON-compatible escaping).
fn js_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\u{2028}' => o.push_str("\\u2028"),
            '\u{2029}' => o.push_str("\\u2029"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[cfg(test)]
mod tests {
    #[test]
    fn js_str_escapes() {
        assert_eq!(super::js_str("a\"b\\c\nd\u{1}\u{2028}"), "\"a\\\"b\\\\c\\nd\\u0001\\u2028\"");
    }
    #[test]
    fn nav_stays_on_doc_and_anchors() {
        assert!(super::navigate("mdv://localhost/x/a%20b%C3%A9.md#sec"));
        let p = std::path::Path::new("/x/a bé #1.md");
        assert_eq!(super::url_path(&format!("{}#sec", super::doc_url(p))).unwrap(), p);
    }
}
