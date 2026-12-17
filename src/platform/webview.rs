//! A native webview for the experimental Shaka/SABR playback backend.
//!
//! Linux: a WebKitGTK webview through `wry`. GTK is single-threaded, so one worker thread owns the
//! GTK main loop (and the `wry::WebView`) for the whole process. The webview lives in a normal
//! GtkWindow (which has a working frame clock and GL surface) that is reparented into the app's
//! X11 video child window and resized to follow it. Binding a GtkWindow directly to a foreign X11
//! window (what wry's raw-window `build` does) left the web content at 1x1 under a window manager.
//!
//! Windows: WebView2 through `wry`, created on the UI thread in the player's popup HWND.

#[cfg(target_os = "linux")]
mod imp {
    use gtk::prelude::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, LazyLock};
    use std::time::{Duration, Instant};
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{ClipOrdering, ConfigureWindowAux, ConnectionExt as _};

    type MessageCallback = Box<dyn Fn(String) + Send + 'static>;

    enum WorkerMsg {
        Create {
            window: u32,
            url: String,
            user_agent: String,
            on_message: MessageCallback,
            reply: Sender<Result<(), String>>,
        },
        Eval(String),
        Close(Sender<()>),
    }

    struct Worker {
        conn: Option<x11rb::rust_connection::RustConnection>,
        webview: Option<wry::WebView>,
        gtk_window: Option<gtk::Window>,
        embed: u32,
        gtk_xid: u32,
        size: (u32, u32),
        last_size_check: Instant,
        ready: Rc<Cell<bool>>,
        pending: Vec<String>,
        on_message: Rc<RefCell<Option<MessageCallback>>>,
        handle: Option<Arc<AtomicBool>>,
    }

    fn worker() -> Sender<WorkerMsg> {
        static WORKER: LazyLock<Sender<WorkerMsg>> = LazyLock::new(|| {
            let (tx, rx) = mpsc::channel::<WorkerMsg>();
            std::thread::spawn(move || {
                if let Err(e) = gtk::init() {
                    eprintln!("gputube: webview: GTK init failed: {e}");
                }
                let conn = x11rb::connect(None).ok().map(|(c, _)| c);
                let worker = Rc::new(RefCell::new(Worker {
                    conn,
                    webview: None,
                    gtk_window: None,
                    embed: 0,
                    gtk_xid: 0,
                    size: (0, 0),
                    last_size_check: Instant::now(),
                    ready: Rc::new(Cell::new(false)),
                    pending: Vec::new(),
                    on_message: Rc::new(RefCell::new(None)),
                    handle: None,
                }));
                let w = worker.clone();
                glib::timeout_add_local(Duration::from_millis(12), move || {
                    let mut w = w.borrow_mut();
                    while let Ok(msg) = rx.try_recv() {
                        match msg {
                            WorkerMsg::Create { window, url, user_agent, on_message, reply } => {
                                if let Err(e) = create(&mut w, window, &url, &user_agent, on_message) {
                                    let _ = reply.send(Err(e));
                                    continue;
                                }
                                let _ = reply.send(Ok(()));
                            }
                            WorkerMsg::Eval(js) => {
                                if w.webview.is_none() {
                                    continue;
                                }
                                if w.ready.get() {
                                    if let Some(wv) = &w.webview {
                                        if let Err(e) = wv.evaluate_script(&js) {
                                            eprintln!("gputube: webview eval: {e}");
                                        }
                                    }
                                } else {
                                    w.pending.push(js);
                                }
                            }
                            WorkerMsg::Close(done) => {
                                if let Some(handle) = w.handle.take() {
                                    handle.store(false, Ordering::SeqCst);
                                }
                                w.webview = None;
                                if let Some(gtk_window) = w.gtk_window.take() {
                                    // SAFETY: the webview is gone and this was the only reference.
                                    unsafe { gtk_window.destroy() };
                                }
                                w.ready = Rc::new(Cell::new(false));
                                w.pending.clear();
                                w.on_message = Rc::new(RefCell::new(None));
                                let _ = done.send(());
                            }
                        }
                    }
                    if w.ready.get() && !w.pending.is_empty() {
                        let pending: Vec<String> = std::mem::take(&mut w.pending);
                        for js in pending {
                            if let Some(wv) = &w.webview {
                                if let Err(e) = wv.evaluate_script(&js) {
                                    eprintln!("gputube: webview eval: {e}");
                                }
                            }
                        }
                    }
                    // Follow the app's video window when the player pane is resized.
                    let mut resized = None;
                    if w.webview.is_some() && w.last_size_check.elapsed() > Duration::from_millis(60) {
                        w.last_size_check = Instant::now();
                        if let Some(conn) = &w.conn {
                            if let Ok(reply) = conn.get_geometry(w.embed) {
                                if let Ok(geom) = reply.reply() {
                                    let size = (geom.width as u32, geom.height as u32);
                                    if size != w.size && size.0 > 1 && size.1 > 1 {
                                        resized = Some((geom.width, geom.height));
                                    }
                                }
                            }
                        }
                    }
                    if let Some((width, height)) = resized {
                        if let Some(conn) = &w.conn {
                            let aux = ConfigureWindowAux::new().width(width as u32).height(height as u32);
                            let _ = conn.configure_window(w.gtk_xid, &aux);
                            let _ = conn.flush();
                        }
                        w.size = (width as u32, height as u32);
                    }
                    glib::ControlFlow::Continue
                });
                gtk::main();
            });
            tx
        });
        WORKER.clone()
    }

    fn create(w: &mut Worker, embed: u32, url: &str, user_agent: &str, on_message: MessageCallback) -> Result<(), String> {
        // A previous webview left behind by a timed-out close.
        w.webview = None;
        if let Some(old) = w.gtk_window.take() {
            // SAFETY: the old webview is gone and this was the only reference.
            unsafe { old.destroy() };
        }
        let gtk_window = gtk::Window::new(gtk::WindowType::Toplevel);
        gtk_window.set_decorated(false);
        gtk_window.set_accept_focus(false);
        gtk_window.set_focus_on_map(false);
        gtk_window.set_skip_taskbar_hint(true);
        gtk_window.set_skip_pager_hint(true);
        gtk_window.set_default_size(16, 9);
        let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
        gtk_window.add(&vbox);
        let ready = Rc::new(Cell::new(false));
        let callback = Rc::new(RefCell::new(Some(on_message)));
        let ready_ipc = ready.clone();
        let callback_ipc = callback.clone();
        let builder = wry::WebViewBuilder::new()
            .with_url(url)
            .with_user_agent(user_agent)
            .with_autoplay(true)
            .with_visible(true)
            .with_focused(false)
            .with_background_color((0, 0, 0, 255))
            .with_ipc_handler(move |req: wry::http::Request<String>| {
                let body = req.body().to_string();
                if body.contains("\"type\":\"ready\"") {
                    ready_ipc.set(true);
                }
                if let Some(cb) = callback_ipc.borrow().as_ref() {
                    cb(body);
                }
            });
        use wry::WebViewBuilderExtUnix;
        let webview = builder.build_gtk(&vbox).map_err(|e| format!("webview: {e}"))?;
        gtk_window.realize();
        let gdk_window = gtk_window.window().ok_or_else(|| "webview: no GDK window".to_string())?;
        // SAFETY: gdk_window is a live GDK X11 window, and gdkx11 runs on the GTK thread here.
        let gtk_xid = unsafe { gdkx11::ffi::gdk_x11_window_get_xid(gdk_window.as_ptr() as *mut _) } as u32;
        let conn = w.conn.as_ref().ok_or_else(|| "webview: no X11 connection".to_string())?;
        let size = conn.get_geometry(embed).ok().and_then(|r| r.reply().ok()).map(|g| (g.width as u32, g.height as u32)).unwrap_or((16, 9));
        let (width, height) = (size.0.max(1), size.1.max(1));
        let aux = ConfigureWindowAux::new().width(width).height(height);
        conn.configure_window(gtk_xid, &aux).map_err(|e| e.to_string())?;
        conn.reparent_window(gtk_xid, embed, 0, 0).map_err(|e| e.to_string())?;
        // The app's pointer layer drives the page's hover controls, so keyboard focus stays in GPUI.
        let _ = conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, gtk_xid, 0, 0, &[]);
        let _ = conn.flush();
        gtk_window.show_all();
        w.gtk_window = Some(gtk_window);
        w.webview = Some(webview);
        w.embed = embed;
        w.gtk_xid = gtk_xid;
        w.size = size;
        w.ready = ready;
        w.pending.clear();
        w.on_message = callback;
        w.handle = Some(Arc::new(AtomicBool::new(true)));
        Ok(())
    }

    pub(crate) struct WebView {
        worker: Sender<WorkerMsg>,
        alive: Arc<AtomicBool>,
    }

    impl WebView {
        pub(crate) fn new(window: u32, url: &str, user_agent: &str, on_message: MessageCallback) -> Result<Self, String> {
            let worker = worker();
            let (reply_tx, reply_rx) = mpsc::channel();
            worker
                .send(WorkerMsg::Create { window, url: url.to_string(), user_agent: user_agent.to_string(), on_message, reply: reply_tx })
                .map_err(|_| "the webview thread stopped".to_string())?;
            match reply_rx.recv_timeout(Duration::from_secs(15)) {
                Ok(Ok(())) => Ok(Self { worker, alive: Arc::new(AtomicBool::new(true)) }),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("the webview did not start".into()),
            }
        }

        pub(crate) fn eval(&self, js: &str) {
            let _ = self.worker.send(WorkerMsg::Eval(js.to_string()));
        }

        pub(crate) fn alive(&self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }
    }

    impl Drop for WebView {
        fn drop(&mut self) {
            self.alive.store(false, Ordering::SeqCst);
            let (tx, rx) = mpsc::channel();
            if self.worker.send(WorkerMsg::Close(tx)).is_ok() {
                let _ = rx.recv_timeout(Duration::from_secs(2));
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, Win32WindowHandle};
    use std::cell::RefCell;
    use std::num::NonZeroIsize;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    type MessageCallback = Box<dyn Fn(String) + Send + 'static>;

    struct Win32Window(isize);
    impl HasWindowHandle for Win32Window {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let handle = Win32WindowHandle::new(NonZeroIsize::new(self.0).ok_or(HandleError::Unavailable)?);
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
        }
    }

    struct State {
        webview: Option<wry::WebView>,
        ready: bool,
        pending: Vec<String>,
    }

    pub(crate) struct WebView {
        state: Rc<RefCell<State>>,
        alive: Arc<AtomicBool>,
    }

    impl WebView {
        pub(crate) fn new(window: u32, url: &str, user_agent: &str, on_message: MessageCallback) -> Result<Self, String> {
            let state = Rc::new(RefCell::new(State { webview: None, ready: false, pending: Vec::new() }));
            let state_ipc = state.clone();
            let builder = wry::WebViewBuilder::new()
                .with_url(url)
                .with_user_agent(user_agent)
                .with_autoplay(true)
                .with_visible(true)
                .with_focused(false)
                .with_background_color((0, 0, 0, 255))
                .with_ipc_handler(move |req: wry::http::Request<String>| {
                    let body = req.body().to_string();
                    if body.contains("\"type\":\"ready\"") {
                        let mut st = state_ipc.borrow_mut();
                        st.ready = true;
                        let pending: Vec<String> = st.pending.drain(..).collect();
                        if let Some(wv) = st.webview.as_ref() {
                            for js in pending {
                                let _ = wv.evaluate_script(&js);
                            }
                        }
                    }
                    on_message(body);
                });
            let webview = builder.build(&Win32Window(window as isize)).map_err(|e| format!("webview: {e}"))?;
            state.borrow_mut().webview = Some(webview);
            Ok(Self { state, alive: Arc::new(AtomicBool::new(true)) })
        }

        pub(crate) fn eval(&self, js: &str) {
            let mut st = self.state.borrow_mut();
            if st.ready {
                if let Some(wv) = st.webview.as_ref() {
                    if let Err(e) = wv.evaluate_script(js) {
                        eprintln!("gputube: webview eval: {e}");
                    }
                }
            } else {
                st.pending.push(js.to_string());
            }
        }

        pub(crate) fn alive(&self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }
    }

    impl Drop for WebView {
        fn drop(&mut self) {
            self.alive.store(false, Ordering::SeqCst);
            self.state.borrow_mut().webview = None;
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    type MessageCallback = Box<dyn Fn(String) + Send + 'static>;

    pub(crate) struct WebView;

    impl WebView {
        pub(crate) fn new(_window: u32, _url: &str, _user_agent: &str, _on_message: MessageCallback) -> Result<Self, String> {
            Err("Shaka/SABR playback needs a supported webview on this system".into())
        }

        pub(crate) fn eval(&self, _js: &str) {}

        pub(crate) fn alive(&self) -> bool {
            false
        }
    }
}

pub(crate) use imp::WebView;
