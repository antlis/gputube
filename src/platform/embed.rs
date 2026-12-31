//! X11 child window inside gputube's own window that mpv renders into (`mpv --wid`).
//! gpui doesn't expose its X11 window id, so we find it via the WM's _NET_CLIENT_LIST + _NET_WM_PID.
//! On Windows mpv draws into an owned popup window over gpui's window (`mpv --wid`); a child HWND
//! would be covered by gpui's DirectComposition surface.

#[cfg(target_os = "linux")]
use x11rb::connection::Connection;
use crate::platform::VideoHost;
#[cfg(target_os = "linux")]
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
#[cfg(target_os = "linux")]
use x11rb::protocol::xproto::{
    AtomEnum, ClipOrdering, ConfigureWindowAux, ConnectionExt, CreateWindowAux, EventMask, Rectangle, WindowClass,
};
#[cfg(target_os = "linux")]
use x11rb::rust_connection::RustConnection;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND},
        Gdi::ClientToScreen,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindow, GetWindowRect, RegisterClassExW, SetWindowPos,
        ShowWindow, GW_CHILD, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SWP_SHOWWINDOW, WINDOWPOS, WM_ERASEBKGND, WM_NCDESTROY, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WNDCLASSEXW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    },
    UI::Input::KeyboardAndMouse::EnableWindow,
};

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq)]
enum Workspace {
    Visible,
    Hidden,
    Repainting,
    Painted,
}

/// i3 unmaps its frame on a workspace switch. The client inside gets no
/// UnmapNotify, and focus changes also happen between visible tiled windows.
#[cfg(target_os = "linux")]
fn watch_workspace(client: u32, tx: async_channel::Sender<bool>) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::protocol::{Event, xproto::{ChangeWindowAttributesAux, MapState}};
    let (conn, _) = x11rb::connect(None)?;
    let viewable = || -> Result<bool, Box<dyn std::error::Error>> {
        Ok(conn.get_window_attributes(client)?.reply()?.map_state == MapState::VIEWABLE)
    };
    let watch = |id| -> Result<(), Box<dyn std::error::Error>> {
        conn.change_window_attributes(id, &ChangeWindowAttributesAux::new()
            .event_mask(EventMask::STRUCTURE_NOTIFY))?.check()?;
        Ok(())
    };
    watch(client)?;
    loop {
        let tree = conn.query_tree(client)?.reply()?;
        let frame = if tree.parent != tree.root {
            watch(tree.parent)?;
            tree.parent
        } else {
            client
        };
        tx.send_blocking(viewable()?)?;
        loop {
            match conn.wait_for_event()? {
                Event::DestroyNotify(e) if e.window == client => return Ok(()),
                Event::ReparentNotify(e) if e.window == client => break,
                Event::UnmapNotify(e) if e.window == frame || e.window == client => tx.send_blocking(false)?,
                Event::MapNotify(e) if e.window == frame || e.window == client => {
                    tx.send_blocking(viewable()?)?;
                }
                _ => {}
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub struct X11Video {
    conn: RustConnection,
    child: u32,
    watch_parent: Option<u32>,
    workspace: Workspace,
    /// Mapped once and kept mapped: hiding clips the window to nothing, so a freshly started
    /// player still sees a mapped window to draw into.
    mapped: bool,
    /// What `set_visible` last asked for; the window is shown only if it also has room.
    wanted: bool,
    /// The video area is too small to show anything (the player pane was dragged away).
    collapsed: bool,
    rect: (i32, i32, u32, u32),
    /// A rectangle (child pixels) cut out of the video's bounding shape so the app's
    /// menu can be drawn over the playing video.
    hole: Option<(u32, u32, u32, u32)>,
    /// Visible rectangle (child pixels) while a layout transition clips the video to the
    /// intersection of consecutive frames, keeping it off panels the app is still presenting.
    clip: Option<(u32, u32, u32, u32)>,
    /// Pointer and keys pass through to the app.
    input_transparent: bool,
}

#[cfg(target_os = "linux")]
impl X11Video {
    /// None on Wayland or if our top-level window can't be found yet.
    fn new() -> Option<Self> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let scr = &conn.setup().roots[screen];
        let (root, depth, visual, colormap) = (scr.root, scr.root_depth, scr.root_visual, scr.default_colormap);
        let parent = find_own_window(&conn, root)?;
        let child = conn.generate_id().ok()?;
        conn.create_window(
            // gpui's window is 32-bit ARGB; mpv draws black into such a child, so use the plain screen visual.
            depth,
            child,
            parent,
            0,
            0,
            16,
            9,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new().background_pixel(0).border_pixel(0).colormap(colormap).event_mask(EventMask::NO_EVENT),
        )
        .ok()?
        .check()
        .map_err(|e| eprintln!("gputube: creating video window failed: {e}"))
        .ok()?;
        // collapsed=true: the real size arrives with the first place(); don't show a 16x9 stub.
        Some(Self {
            conn, child, watch_parent: Some(parent), workspace: Workspace::Visible,
            mapped: false, wanted: false, collapsed: true, rect: (0, 0, 16, 9),
            hole: None, clip: None, input_transparent: false,
        })
    }

    fn id(&self) -> u32 {
        self.child
    }

    /// Position in device pixels relative to gputube's window. While `clip_to_previous` is
    /// set, restrict the visible shape to consecutive rects so an asynchronously presented
    /// frame cannot let the child overlap a panel that is still on screen.
    fn place(&mut self, x: i32, y: i32, w: u32, h: u32, clip_to_previous: bool) {
        let collapsed = w < 40 || h < 40;
        let old = self.rect;
        let old_valid = old.2 >= 40 && old.3 >= 40 && !self.collapsed;
        let mut changed = false;
        let mut clip = None;
        if clip_to_previous && old_valid && !collapsed && old != (x, y, w, h) {
            let (x0, y0) = (x.max(old.0), y.max(old.1));
            let (x1, y1) = (
                (x + w as i32).min(old.0 + old.2 as i32),
                (y + h as i32).min(old.1 + old.3 as i32),
            );
            let (cw, ch) = ((x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32);
            clip = Some(((x0 - x) as u32, (y0 - y) as u32, cw, ch));
        }
        if self.clip != clip {
            self.clip = clip;
            changed = true;
        }
        // Size and position first, so the window is never shown at its 16x9 stub.
        if !collapsed && self.rect != (x, y, w, h) {
            self.rect = (x, y, w, h);
            let aux = ConfigureWindowAux::new().x(x).y(y).width(w).height(h);
            let _ = self.conn.configure_window(self.child, &aux);
            let _ = self.conn.flush();
            changed = true;
        }
        if collapsed != self.collapsed {
            self.collapsed = collapsed;
            changed = true;
        }
        if changed {
            self.apply();
        }
    }

    fn set_input_transparent(&mut self, on: bool) {
        self.input_transparent = on;
        self.apply_input_shape();
    }

    fn input_rects(&self) -> Vec<Rectangle> {
        if !self.input_transparent && self.wanted && !self.collapsed {
            let (x, y, w, h) = self.clip.unwrap_or((0, 0, self.rect.2, self.rect.3));
            vec![Rectangle {
                x: x.min(i16::MAX as u32) as i16,
                y: y.min(i16::MAX as u32) as i16,
                width: w.min(u16::MAX as u32) as u16,
                height: h.min(u16::MAX as u32) as u16,
            }]
        } else {
            Vec::new()
        }
    }

    fn apply_input_shape(&mut self) {
        let rects = self.input_rects();
        let _ = self.conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, self.child, 0, 0, &rects);
        let _ = self.conn.flush();
    }

    /// Where the video area starts, in device pixels relative to the app's window.
    fn origin(&self) -> (i32, i32) {
        (self.rect.0, self.rect.1)
    }

    fn can_overlay(&self) -> bool {
        true
    }

    fn bounds(&self) -> (i32, i32, u32, u32) {
        self.rect
    }

    fn set_visible(&mut self, visible: bool) {
        self.wanted = visible;
        self.apply();
    }

    fn set_hole(&mut self, hole: Option<(i32, i32, u32, u32)>) {
        let local = hole.and_then(|(x, y, w, h)| {
            let x0 = (x - self.rect.0).clamp(0, self.rect.2 as i32);
            let y0 = (y - self.rect.1).clamp(0, self.rect.3 as i32);
            let x1 = (x + w as i32 - self.rect.0).clamp(0, self.rect.2 as i32);
            let y1 = (y + h as i32 - self.rect.1).clamp(0, self.rect.3 as i32);
            (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
        });
        if self.hole != local {
            self.hole = local;
            self.apply();
        }
    }

    fn apply(&mut self) {
        let show = self.wanted && !self.collapsed && self.workspace == Workspace::Visible;
        // Hide by clipping the bounding shape to nothing instead of unmapping: mpv keeps drawing
        // into a mapped window, so the first frame is there when the window is shown again.
        let (fx, fy, fw, fh) = self.clip.unwrap_or((0, 0, self.rect.2, self.rect.3));
        let full = Rectangle {
            x: fx.min(i16::MAX as u32) as i16,
            y: fy.min(i16::MAX as u32) as i16,
            width: fw.min(u16::MAX as u32) as u16,
            height: fh.min(u16::MAX as u32) as u16,
        };
        let rects = if !show || full.width == 0 || full.height == 0 {
            Vec::new()
        } else if let Some((hx, hy, hw, hh)) = self.hole {
            let fx0 = full.x as i32;
            let fy0 = full.y as i32;
            let fx1 = fx0 + full.width as i32;
            let fy1 = fy0 + full.height as i32;
            let x0 = (hx as i32).max(fx0);
            let y0 = (hy as i32).max(fy0);
            let x1 = (hx + hw).min(fx1 as u32) as i32;
            let y1 = (hy + hh).min(fy1 as u32) as i32;
            let coord = |v: i32| v.min(i16::MAX as i32) as i16;
            if x0 == fx0 && y0 == fy0 && x1 == fx1 && y1 == fy1 {
                Vec::new()
            } else if x1 <= x0 || y1 <= y0 {
                vec![full]
            } else {
                let mut out = Vec::new();
                if y0 > fy0 {
                    out.push(Rectangle { x: coord(fx0), y: coord(fy0), width: full.width, height: (y0 - fy0) as u16 });
                }
                if y1 < fy1 {
                    out.push(Rectangle { x: coord(fx0), y: coord(y1), width: full.width, height: (fy1 - y1) as u16 });
                }
                if x0 > fx0 {
                    out.push(Rectangle { x: coord(fx0), y: coord(y0), width: (x0 - fx0) as u16, height: (y1 - y0) as u16 });
                }
                if x1 < fx1 {
                    out.push(Rectangle { x: coord(x1), y: coord(y0), width: (fx1 - x1) as u16, height: (y1 - y0) as u16 });
                }
                out
            }
        } else {
            vec![full]
        };
        let _ = self.conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, self.child, 0, 0, &rects);
        let input = self.input_rects();
        let _ = self.conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, self.child, 0, 0, &input);
        if !self.mapped {
            self.mapped = true;
            let _ = self.conn.map_window(self.child);
        }
        let _ = self.conn.flush();
    }
}

#[cfg(target_os = "linux")]
fn find_own_window(conn: &RustConnection, root: u32) -> Option<u32> {
    let atom = |name: &[u8]| Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom);
    let (client_list, pid_atom) = (atom(b"_NET_CLIENT_LIST")?, atom(b"_NET_WM_PID")?);
    let clients = conn.get_property(false, root, client_list, AtomEnum::WINDOW, 0, 4096).ok()?.reply().ok()?;
    let pid = std::process::id();
    clients.value32()?.find(|&w| {
        conn.get_property(false, w, pid_atom, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32()?.next())
            == Some(pid)
    })
}

#[cfg(windows)]
const VIDEO_CLASS: &[u16] = &[71, 80, 85, 84, 117, 98, 101, 86, 105, 100, 101, 111, 0]; // "GPUTubeVideo\0"
#[cfg(windows)]
static PARENT_HWND: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
#[cfg(windows)]
static CLASS_OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
/// The video popup, and where it sits in the app's client area, for the window-move hook.
#[cfg(windows)]
static POPUP_HWND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(windows)]
static POPUP_X: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
#[cfg(windows)]
static POPUP_Y: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
#[cfg(windows)]
static DESIRED_SX: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(i32::MIN);
#[cfg(windows)]
static DESIRED_SY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(i32::MIN);
#[cfg(windows)]
static DESIRED_SW: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
#[cfg(windows)]
static DESIRED_SH: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

#[cfg(windows)]
unsafe extern "system" fn video_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    const WM_NCHITTEST: u32 = 0x0084;
    const WM_SYSCOMMAND: u32 = 0x0112;
    const WM_MOVING: u32 = 0x0216;
    const SC_MOVE: usize = 0xF010;
    const HTCLIENT: isize = 1;
    if msg == WM_ERASEBKGND {
        1
    } else if msg == WM_NCHITTEST {
        HTCLIENT as LRESULT
    } else if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_MOVE {
        0
    } else if msg == WM_MOVING {
        // Keep the popup where place() put it.
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(hwnd, &mut r) };
        unsafe { *(lparam as *mut RECT) = r };
        1
    } else if msg == WM_WINDOWPOSCHANGING {
        let wp = lparam as *mut WINDOWPOS;
        if !wp.is_null() {
            let sx = DESIRED_SX.load(std::sync::atomic::Ordering::Relaxed);
            let sy = DESIRED_SY.load(std::sync::atomic::Ordering::Relaxed);
            let sw = DESIRED_SW.load(std::sync::atomic::Ordering::Relaxed);
            let sh = DESIRED_SH.load(std::sync::atomic::Ordering::Relaxed);
            if sx != i32::MIN && sw > 0 && sh > 0 {
                unsafe {
                    (*wp).x = sx;
                    (*wp).y = sy;
                    (*wp).cx = sw;
                    (*wp).cy = sh;
                    (*wp).flags &= !(SWP_NOMOVE | SWP_NOSIZE);
                }
            }
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(windows)]
unsafe extern "system" fn mpv_child_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    const WM_MOVING: u32 = 0x0216;
    const WM_NCHITTEST: u32 = 0x0084;
    const WM_SYSCOMMAND: u32 = 0x0112;
    const SC_MOVE: usize = 0xF010;
    const HTCLIENT: isize = 1;
    if msg == WM_NCHITTEST {
        return HTCLIENT as LRESULT;
    }
    if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_MOVE {
        return 0;
    }
    if msg == WM_WINDOWPOSCHANGING {
        let wp = lparam as *mut WINDOWPOS;
        if !wp.is_null() {
            let sw = DESIRED_SW.load(std::sync::atomic::Ordering::Relaxed);
            let sh = DESIRED_SH.load(std::sync::atomic::Ordering::Relaxed);
            if sw > 0 && sh > 0 {
                unsafe {
                    (*wp).x = 0;
                    (*wp).y = 0;
                    (*wp).cx = sw;
                    (*wp).cy = sh;
                    (*wp).flags &= !(SWP_NOMOVE | SWP_NOSIZE);
                }
            }
        }
    } else if msg == WM_MOVING {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe {
            let _ = GetWindowRect(hwnd, &mut r);
            *(lparam as *mut RECT) = r;
        }
        return 1;
    } else if msg == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(hwnd, mpv_child_proc, id) };
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(windows)]
type SubclassProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;

#[cfg(windows)]
#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(hwnd: HWND, proc: SubclassProc, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(hwnd: HWND, proc: SubclassProc, id: usize) -> i32;
    fn DefSubclassProc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
}

/// Keeps the popup glued to the app's client area when the window is moved or resized.
#[cfg(windows)]
unsafe extern "system" fn parent_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    use std::sync::atomic::Ordering::Relaxed;
    match msg {
        WM_WINDOWPOSCHANGED => {
            let popup = POPUP_HWND.load(Relaxed);
            if popup != 0 {
                let mut pt = POINT { x: POPUP_X.load(Relaxed), y: POPUP_Y.load(Relaxed) };
                // No z-order change: ownership keeps the popup right above the app window.
                unsafe {
                    let _ = ClientToScreen(hwnd, &mut pt);
                    DESIRED_SX.store(pt.x, Relaxed);
                    DESIRED_SY.store(pt.y, Relaxed);
                    SetWindowPos(popup as HWND, std::ptr::null_mut(), pt.x, pt.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
        WM_NCDESTROY => {
            unsafe {
                RemoveWindowSubclass(hwnd, parent_proc, id);
            }
            POPUP_HWND.store(0, Relaxed);
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// A borderless window over the player pane; mpv draws into it through `--wid`.
/// It is an owned popup (not a WS_CHILD) so gpui's DXGI swapchain on the parent
/// window cannot cover it.
#[cfg(windows)]
pub struct Win32Video {
    parent: usize,
    child: usize,
    shown: bool,
    wanted: bool,
    collapsed: bool,
    /// mpv's window inside the popup, once it exists; enabled so it gets mouse input.
    mpv_child: usize,
    rect: (i32, i32, u32, u32),
}

#[cfg(windows)]
impl Win32Video {
    fn new() -> Option<Self> {
        let parent = *PARENT_HWND.get()?;
        let ok = *CLASS_OK.get_or_init(|| unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            if module.is_null() {
                return false;
            }
            let mut class: WNDCLASSEXW = std::mem::zeroed();
            class.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            class.lpfnWndProc = Some(video_proc);
            class.hInstance = module;
            class.lpszClassName = VIDEO_CLASS.as_ptr();
            RegisterClassExW(&class) != 0
        });
        if !ok {
            return None;
        }
        let child = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                VIDEO_CLASS.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                16,
                9,
                parent as HWND,
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        if child.is_null() {
            return None;
        }
        POPUP_HWND.store(child as usize, std::sync::atomic::Ordering::Relaxed);
        // Best effort: without the hook the video only re-aligns on the next layout pass.
        unsafe {
            SetWindowSubclass(parent as HWND, parent_proc, 1, 0);
            // Windows 11 rounds top-level corners; the video has to reach the pane's corners.
            let round: i32 = DWMWCP_DONOTROUND;
            DwmSetWindowAttribute(
                child,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &round as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }
        // collapsed=true: the real size arrives with the first place(); don't show a 16x9 stub.
        Some(Self {
            parent,
            child: child as usize,
            shown: false,
            wanted: false,
            collapsed: true,
            mpv_child: 0,
            rect: (0, 0, 16, 9),
        })
    }

    fn hwnd(&self) -> HWND {
        self.child as HWND
    }

    // shortcut: mpv's --wid takes a uint32_t HWND; Windows user handles fit today,
    // upgrade to libmpv's render API if a handle ever needs all 64 bits.
    fn id(&self) -> u32 {
        self.child as u32
    }

    fn place(&mut self, x: i32, y: i32, w: u32, h: u32) {
        unsafe {
            // mpv creates its --wid child disabled, so it gets no mouse input (hover, clicks).
            // It may also recreate it on a video output change, hence the handle check.
            let child = GetWindow(self.hwnd(), GW_CHILD) as usize;
            if child != 0 && child != self.mpv_child {
                let _ = SetWindowSubclass(child as HWND, mpv_child_proc, 2, 0);
                EnableWindow(child as HWND, 1);
                self.mpv_child = child;
            } else if child != 0 {
                EnableWindow(child as HWND, 1);
                self.mpv_child = child;
            }
        }
        let collapsed = w < 40 || h < 40;
        // Size and position first, so the window is never shown at its 16x9 stub.
        if !collapsed {
            self.rect = (x, y, w, h);
            let mut pt = POINT { x, y };
            unsafe {
                // place() gives client coords; the owned popup needs screen coords.
                let _ = ClientToScreen(self.parent as HWND, &mut pt);
                DESIRED_SX.store(pt.x, std::sync::atomic::Ordering::Relaxed);
                DESIRED_SY.store(pt.y, std::sync::atomic::Ordering::Relaxed);
                DESIRED_SW.store(w as i32, std::sync::atomic::Ordering::Relaxed);
                DESIRED_SH.store(h as i32, std::sync::atomic::Ordering::Relaxed);
                SetWindowPos(self.hwnd(), std::ptr::null_mut(), pt.x, pt.y, w as i32, h as i32, SWP_NOACTIVATE);
                // Keep mpv's child filling the popup; it can drift/move otherwise.
                let child = GetWindow(self.hwnd(), GW_CHILD);
                if !child.is_null() {
                    SetWindowPos(child, std::ptr::null_mut(), 0, 0, w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            POPUP_X.store(x, std::sync::atomic::Ordering::Relaxed);
            POPUP_Y.store(y, std::sync::atomic::Ordering::Relaxed);
        }
        if collapsed != self.collapsed {
            self.collapsed = collapsed;
            self.apply();
        }
    }

    fn set_visible(&mut self, visible: bool) {
        self.wanted = visible;
        self.apply();
    }

    fn apply(&mut self) {
        let show = self.wanted && !self.collapsed;
        if self.shown == show {
            return;
        }
        self.shown = show;
        unsafe {
            if show {
                // Keep it above the owner's DirectComposition surface (no NOZORDER: ownership alone wasn't enough).
                SetWindowPos(
                    self.hwnd(),
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else {
                ShowWindow(self.hwnd(), SW_HIDE);
            }
        }
    }

    fn origin(&self) -> (i32, i32) {
        (self.rect.0, self.rect.1)
    }

    fn bounds(&self) -> (i32, i32, u32, u32) {
        self.rect
    }
}

#[cfg(windows)]
impl Drop for Win32Video {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(self.parent as HWND, parent_proc, 1);
            POPUP_HWND.store(0, std::sync::atomic::Ordering::Relaxed);
            DestroyWindow(self.hwnd());
        }
    }
}

/// Where the video goes: an X11 child window under Linux, a Wayland subsurface there when
/// available, an owned Win32 popup over the player pane on Windows, or mpv's own window elsewhere.
pub enum Embed {
    #[cfg(target_os = "linux")]
    Gpu(crate::platform::gpu_video::GpuVideo),
    #[cfg(target_os = "linux")]
    X11(X11Video),
    #[cfg(target_os = "linux")]
    Wayland(crate::platform::embed_wayland::WaylandVideo),
    #[cfg(windows)]
    Win32(Win32Video),
    #[cfg(not(any(target_os = "linux", windows)))]
    OwnWindow,
}

/// The app's own window, for the Wayland video surface (see `embed_wayland`): the `wl_display` and
/// `wl_surface` pointers, as numbers. Set once, when the window exists.
#[cfg(target_os = "linux")]
static WAYLAND_WINDOW: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
pub fn set_window(window: &gpui::Window) {
    // gpui 0.2.2 doesn't implement HasWindowHandle for X11 (panics with "not implemented")
    // and picks X11 unless WAYLAND_DISPLAY is non-empty (see gpui's guess_compositor).
    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        return;
    }
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let (Ok(w), Ok(d)) = (HasWindowHandle::window_handle(window), HasDisplayHandle::display_handle(window)) else {
        return;
    };
    if let (RawWindowHandle::Wayland(w), RawDisplayHandle::Wayland(d)) = (w.as_raw(), d.as_raw()) {
        let _ = WAYLAND_WINDOW.set((d.display.as_ptr() as usize, w.surface.as_ptr() as usize));
    }
}

#[cfg(windows)]
pub fn set_window(window: &gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window) {
        if let RawWindowHandle::Win32(h) = handle.as_raw() {
            let _ = PARENT_HWND.set(h.hwnd.get() as usize);
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn set_window(_: &gpui::Window) {}

#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
impl Embed {
    /// None if there is no window to put the video in yet (X11: not in the window manager's list).
    /// The second value explains why the opt-in GPU path fell back to the native window.
    pub fn cleanup(&mut self) -> Option<crate::platform::GpuShutdown> {
        #[cfg(target_os = "linux")]
        if let Self::Gpu(video) = self {
            return Some(video.begin_shutdown());
        }
        None
    }

    pub fn new(
        gpu: bool,
        wake: async_channel::Sender<()>,
        wake_poll: async_channel::Sender<()>,
        gpu_uuid: Option<[u8; 16]>,
    ) -> (Option<Self>, Option<String>) {
        let _ = (&wake, &wake_poll, gpu_uuid);
        #[cfg(not(target_os = "linux"))]
        let fallback = gpu.then(|| "GPU video textures are not implemented on this platform".to_string());
        #[cfg(target_os = "linux")]
        let mut fallback = None;
        #[cfg(target_os = "linux")]
        if gpu {
            match crate::platform::gpu_video::GpuVideo::new(wake, wake_poll, gpu_uuid) {
                Ok(video) => return (Some(Self::Gpu(video)), fallback),
                Err(e) => {
                    eprintln!("gputube: GPU video unavailable ({e}); using native playback");
                    fallback = Some(e);
                }
            }
        }
        #[cfg(target_os = "linux")]
        {
            if let Some(x) = X11Video::new() {
                return (Some(Self::X11(x)), fallback);
            }
            // Under Wayland the app plays the video itself, with libmpv, into a subsurface (see
            // `embed_wayland`). Without libmpv or EGL it says so once and mpv opens its own window.
            static FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let Some(&(display, surface)) = WAYLAND_WINDOW.get() else {
                return (None, fallback);
            };
            if FAILED.load(std::sync::atomic::Ordering::Relaxed) {
                return (None, fallback);
            }
            let video = crate::platform::libmpv::LibMpv::load()
                .map_err(|e| eprintln!("gputube: the video can't play inside the window under Wayland ({e}); mpv opens its own window"))
                .ok()
                .and_then(|_| crate::platform::embed_wayland::WaylandVideo::new(display, surface));
            if video.is_none() {
                FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            (video.map(Self::Wayland), fallback)
        }
        #[cfg(windows)]
        {
            return (Win32Video::new().map(Self::Win32), fallback);
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        (Some(Self::OwnWindow), fallback)
    }

    /// Keep mpv clipped while hidden, then give GPUI one complete paint before
    /// revealing the child. Use the same shape logic as menus and audio-only mode.
    #[cfg(target_os = "linux")]
    pub fn sync_workspace(embed: &std::rc::Rc<std::cell::RefCell<Self>>, window: &mut gpui::Window, cx: &gpui::App) {
        let Self::X11(video) = &mut *embed.borrow_mut() else { return };
        if let Some(parent) = video.watch_parent.take() {
            let (tx, rx) = async_channel::bounded(8);
            let _ = std::thread::Builder::new().name("x11-workspace".into()).spawn(move || {
                let _ = watch_workspace(parent, tx);
            });
            let weak = std::rc::Rc::downgrade(embed);
            window.spawn(cx, async move |cx| {
                loop {
                    let event = rx.recv().await;
                    let Some(embed) = weak.upgrade() else { break };
                    let Self::X11(video) = &mut *embed.borrow_mut() else { break };
                    match event {
                        Ok(false) => {
                            video.workspace = Workspace::Hidden;
                            video.apply();
                        }
                        Ok(true) if video.workspace == Workspace::Hidden => {
                            video.workspace = Workspace::Repainting;
                            if cx.update(|window, _| window.refresh()).is_err() { break; }
                        }
                        Ok(true) => {}
                        Err(_) => {
                            // Fail open if the monitor loses its connection.
                            video.workspace = Workspace::Visible;
                            video.apply();
                            break;
                        }
                    }
                }
            }).detach();
        }
        if video.workspace == Workspace::Repainting {
            // A second switch before the callback must wait for its own paint.
            video.workspace = Workspace::Painted;
            let embed = embed.clone();
            window.on_next_frame(move |_, _| {
                let Self::X11(video) = &mut *embed.borrow_mut() else { return };
                if video.workspace == Workspace::Painted {
                    video.workspace = Workspace::Visible;
                    video.apply();
                }
            });
        }
    }

    /// The window for `mpv --wid`; None when mpv has its own window.
    pub fn id(&self) -> Option<u32> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(_) => None,
            #[cfg(target_os = "linux")]
            Self::X11(x) => Some(x.id()),
            #[cfg(target_os = "linux")]
            Self::Wayland(_) => None,
            #[cfg(windows)]
            Self::Win32(v) => Some(v.id()),
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => None,
        }
    }

    /// Where to start mpv in this process (Wayland or GPU scene); None when mpv draws into a child window.
    pub fn host(&self) -> Option<std::sync::Arc<dyn VideoHost>> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(v) => Some(v.host()),
            #[cfg(target_os = "linux")]
            Self::X11(_) => None,
            #[cfg(target_os = "linux")]
            Self::Wayland(v) => Some(v.host()),
            #[cfg(windows)]
            Self::Win32(_) => None,
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => None,
        }
    }

    /// Position in device pixels relative to the app's window; `scale` is the window's scale factor.
    pub fn place(&mut self, x: i32, y: i32, w: u32, h: u32, scale: f32, clip_to_previous: bool) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(v) => v.place(x, y, w, h, scale),
            #[cfg(target_os = "linux")]
            Self::X11(v) => v.place(x, y, w, h, clip_to_previous),
            #[cfg(target_os = "linux")]
            Self::Wayland(v) => {
                let _ = clip_to_previous;
                v.place(x, y, w, h, scale);
            }
            #[cfg(windows)]
            Self::Win32(v) => {
                let _ = clip_to_previous;
                v.place(x, y, w, h);
            }
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => {
                let _ = (x, y, w, h, scale, clip_to_previous);
            }
        }
    }

    /// A pointer position in the window (logical pixels) as a position in the video: what the
    /// player passes to an mpv without a window of its own.
    pub fn video_point(&self, x: f32, y: f32, scale: f32) -> (i32, i32) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(v) => v.video_point(x, y, scale),
            #[cfg(target_os = "linux")]
            Self::X11(v) => ((x * scale).round() as i32 - v.origin().0, (y * scale).round() as i32 - v.origin().1),
            #[cfg(target_os = "linux")]
            Self::Wayland(v) => v.video_point(x, y, scale),
            #[cfg(windows)]
            Self::Win32(v) => ((x * scale).round() as i32 - v.origin().0, (y * scale).round() as i32 - v.origin().1),
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => (0, 0),
        }
    }

    /// Convert a point in mpv's video coordinates to window device pixels.
    pub fn window_point(&self, at: (f64, f64)) -> (f64, f64) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(v) => v.window_point(at),
            #[cfg(target_os = "linux")]
            Self::X11(v) => { let (ox, oy) = v.origin(); (ox as f64 + at.0, oy as f64 + at.1) }
            #[cfg(target_os = "linux")]
            Self::Wayland(v) => { let (ox, oy) = v.origin(); (ox as f64 + at.0, oy as f64 + at.1) }
            #[cfg(windows)]
            Self::Win32(v) => { let (ox, oy) = v.origin(); (ox as f64 + at.0, oy as f64 + at.1) }
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => at,
        }
    }

    /// Cut `hole` (window device pixels) out of the video window so menus can draw over it.
    pub fn set_hole(&mut self, hole: Option<(i32, i32, u32, u32)>) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(_) => {}
            #[cfg(target_os = "linux")]
            Self::X11(v) => v.set_hole(hole),
            #[cfg(target_os = "linux")]
            Self::Wayland(_) => {}
            #[cfg(windows)]
            Self::Win32(_) => {}
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => {}
        }
    }

    /// Whether the video window sits above the app's surface and needs a shape hole for menus.
    pub fn can_overlay(&self) -> bool {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(_) => true,
            #[cfg(target_os = "linux")]
            Self::X11(v) => v.can_overlay(),
            #[cfg(target_os = "linux")]
            Self::Wayland(_) => false,
            #[cfg(windows)]
            Self::Win32(_) => false,
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => false,
        }
    }

    /// The video window's bounds in window device pixels.
    pub fn bounds(&self) -> (i32, i32, u32, u32) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(v) => v.bounds(),
            #[cfg(target_os = "linux")]
            Self::X11(v) => v.bounds(),
            #[cfg(target_os = "linux")]
            Self::Wayland(v) => v.bounds(),
            #[cfg(windows)]
            Self::Win32(v) => v.bounds(),
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => (0, 0, 0, 0),
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(v) => v.set_visible(visible),
            #[cfg(target_os = "linux")]
            Self::X11(v) => v.set_visible(visible),
            #[cfg(target_os = "linux")]
            Self::Wayland(v) => v.set_visible(visible),
            #[cfg(windows)]
            Self::Win32(v) => v.set_visible(visible),
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => {}
        }
    }

    /// Whether hiding keeps the window mapped so a freshly started player can draw into it.
    pub fn hides_mapped(&self) -> bool {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(_) | Self::X11(_) | Self::Wayland(_) => true,
            #[cfg(windows)]
            Self::Win32(_) => false,
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => false,
        }
    }

    /// Whether the video is drawn inside GPUI's scene (and can be overlaid by GPUI elements).
    pub fn draws_in_gpui(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            matches!(self, Self::Gpu(_))
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// mpv can confirm the load before the first texture is ready to paint.
    pub fn waiting_for_picture(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Self::Gpu(v) = self {
            return v.waiting_for_picture();
        }
        false
    }

    /// Paint the GPU-backed video into the current GPUI scene.
    pub fn paint_gpu_video(&mut self, window: &mut gpui::Window, bounds: gpui::Bounds<gpui::Pixels>) {
        #[cfg(target_os = "linux")]
        if let Self::Gpu(v) = self {
            v.paint(window, bounds);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (window, bounds);
    }

    /// Why the GPU video path failed (none for native playback).
    pub fn gpu_error(&self) -> Option<super::GpuFallback> {
        #[cfg(target_os = "linux")]
        if let Self::Gpu(v) = self {
            return v.error();
        }
        None
    }

    /// Human-readable active video backend (and GPU details when active).
    pub fn diagnostic(&self) -> String {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(v) => v.diagnostic(),
            #[cfg(target_os = "linux")]
            Self::X11(_) => "native-x11".to_string(),
            #[cfg(target_os = "linux")]
            Self::Wayland(_) => "native-wayland".to_string(),
            #[cfg(windows)]
            Self::Win32(_) => "native-win32".to_string(),
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => "mpv-window".to_string(),
        }
    }

    /// Let the pointer and keys pass through the video window to the app.
    pub fn set_input_transparent(&mut self, on: bool) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Gpu(_) => {}
            #[cfg(target_os = "linux")]
            Self::X11(v) => v.set_input_transparent(on),
            #[cfg(target_os = "linux")]
            Self::Wayland(_) => {}
            #[cfg(windows)]
            Self::Win32(_) => {}
            #[cfg(not(any(target_os = "linux", windows)))]
            Self::OwnWindow => {}
        }
    }
}
