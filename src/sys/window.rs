//! The program's window: a top-level window without a frame but with the
//! system shadow, sharp on every screen, and the message loop that drives it.
//!
//! Windows sends messages to one function, the window procedure. While the
//! owner is busy with one message, Windows may send another (a resize asked
//! from inside a handler arrives before that handler returns). Those are
//! parked here and delivered right after, so the owner is never handling two
//! messages at once.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, GetDpiForWindow,
    GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HRESULT, PCWSTR, w};

use crate::error::Result;
use crate::sys::PixelSize;

const CLASS: PCWSTR = w!("FolioWindow");

/// Ask to draw a frame. Several asks before one frame count as one.
pub const FRAME: u32 = WM_APP + 1;
/// A worker thread has something to hand over.
pub const WAKE: u32 = WM_APP + 2;
/// The window, as light to pass around as a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window(pub HWND);

/// How the window starts. Sizes are in points of 96 to the inch, as 1.1.0's.
pub struct Options {
    pub title: &'static str,
    pub width: i32,
    pub height: i32,
    pub min_width: i32,
    pub min_height: i32,
}

/// What the window tells the part of the program that owns it.
pub trait Events {
    /// The window exists. Nothing is drawn on it yet. A failure here ends
    /// the program with that failure.
    fn opened(&mut self, _window: Window) -> crate::error::Result<()> {
        Ok(())
    }
    /// A message from Windows. Answer it with a value, or give it back with
    /// `None` to have Windows answer it.
    fn message(
        &mut self,
        window: Window,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT>;
    /// Every message sent so far has been handled: the moment to draw a
    /// frame that was asked for.
    fn settled(&mut self, _window: Window) {}
}

/// The owner as this thread keeps it. It is attached only while `run` runs,
/// which is as long as the owner lives; the types cannot know that, so the
/// pointer's lifetime is widened in `attach`, in this one place.
type Owner = Option<*mut dyn Events>;

thread_local! {
    /// The folder the window placement is remembered in, when this
    /// exe is Folio.exe itself (see `sys::window_state`).
    static PLACEMENT_FOLDER: RefCell<Option<std::path::PathBuf>> =
        const { RefCell::new(None) };
    /// The remembered placement was maximized: `show` honours it.
    static PENDING_MAXIMIZED: Cell<bool> = const { Cell::new(false) };
    /// When the placement was last written, for the move debounce.
    static PLACEMENT_SAVED: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static OWNER: Cell<Owner> = const { Cell::new(None) };
    /// Above zero while the owner is handling something.
    static BUSY: Cell<u32> = const { Cell::new(0) };
    /// Messages that came while the owner was busy.
    static PARKED: RefCell<VecDeque<(HWND, u32, WPARAM, LPARAM)>> = const { RefCell::new(VecDeque::new()) };
    /// The smallest size, in points; scaled by the window's own
    /// screen when Windows asks, so moving to a denser screen does
    /// not shrink the minimum in points.
    static MIN_SIZE: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    static EXIT: Cell<i32> = const { Cell::new(0) };
    /// The window has been destroyed: the loop ends after the
    /// current dispatch, without waiting for WM_QUIT to be
    /// retrieved. WM_QUIT is the lowest-priority message there
    /// is; a queue that keeps receiving posted frame/timer/wake
    /// messages can starve it, leaving a windowless process
    /// spinning instead of exiting.
    static DESTROYED: Cell<bool> = const { Cell::new(false) };
}

/// Keeps the owner attached for as long as it lives. On every way out, even
/// a panic, the owner is let go before its stack goes away.
struct Attached;

impl Drop for Attached {
    fn drop(&mut self) {
        OWNER.with(|owner| owner.set(None));
    }
}

fn attach(events: &mut dyn Events) -> Owner {
    Some(unsafe {
        std::mem::transmute::<*mut (dyn Events + '_), *mut (dyn Events + 'static)>(events)
    })
}

/// Give the owner to one step, alone. Anything Windows sends meanwhile is
/// parked, and delivered right after the step, oldest first.
///
/// A panic inside a step must not unwind into Windows, which would end
/// the program on the spot and lose unsaved text: it is caught here (the
/// panic hook has already logged it), the step counts as unanswered, and
/// the program carries on so autosave still runs.
fn alone<R>(owner: *mut dyn Events, step: impl FnOnce(&mut dyn Events) -> R) -> Option<R> {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    // SAFETY: the owner is the one `run` was given, alive as long as
    // `Attached` is. `BUSY` keeps every other use out while the step runs,
    // so it is never in use twice at once.
    let events = unsafe { &mut *owner };
    BUSY.with(|busy| busy.set(1));
    let result = catch_unwind(AssertUnwindSafe(|| step(&mut *events))).ok();
    // Parked delivery is bounded: a handler that keeps sending itself
    // messages (a resize/frame/recovery cycle) must not turn this drain
    // into the program's permanent loop. Once the window is destroyed,
    // only WM_CLOSE is still delivered — it carries the final flush —
    // and everything else parked behind it is dropped, because acting
    // on a dead window (resize, focus, paint) is how a closed Folio
    // kept working, and burning CPU, with no window on screen.
    let mut delivered = 0usize;
    while let Some((hwnd, message, wparam, lparam)) =
        PARKED.with(|parked| parked.borrow_mut().pop_front())
    {
        delivered += 1;
        if delivered > 512 {
            PARKED.with(|parked| parked.borrow_mut().clear());
            break;
        }
        if DESTROYED.with(|destroyed| destroyed.get()) && message != WM_CLOSE {
            continue;
        }
        let _ = catch_unwind(AssertUnwindSafe(|| {
            events.message(Window(hwnd), message, wparam, lparam)
        }));
    }
    BUSY.with(|busy| busy.set(0));
    result
}

/// Hand a message to the owner. One that arrives while the owner is busy
/// waits its turn, and Windows answers it instead.
fn deliver(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let owner = OWNER.with(|owner| owner.get())?;
    if BUSY.with(|busy| busy.get()) != 0 {
        PARKED.with(|parked| {
            parked
                .borrow_mut()
                .push_back((hwnd, message, wparam, lparam))
        });
        return None;
    }
    alone(owner, |events| {
        events.message(Window(hwnd), message, wparam, lparam)
    })
    .flatten()
}

/// Tell the owner that every message sent so far has been handled.
fn settle(window: Window) {
    let Some(owner) = OWNER.with(|owner| owner.get()) else {
        return;
    };
    if BUSY.with(|busy| busy.get()) == 0 {
        alone(owner, |events| events.settled(window));
    }
}

/// Make the program sharp on every screen: each window is drawn at the
/// pixels of the screen it is on. Call before the first window exists.
pub fn sharp_on_every_screen() -> Result<()> {
    // Windows refuses to change the awareness once a window exists
    // (ERROR_ACCESS_DENIED); that only means it was already set, by an
    // earlier call or the manifest, so it is not a failure.
    match unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        Ok(()) => Ok(()),
        Err(error) if error.code().0 as u32 & 0xFFFF == 5 => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// The pixels per inch a point of 96 becomes on this window's screen.
pub fn dpi(window: Window) -> u32 {
    let dpi = unsafe { GetDpiForWindow(window.0) };
    if dpi == 0 { 96 } else { dpi }
}

/// Turn points of 96 into pixels.
pub fn scale(points: i32, dpi: u32) -> i32 {
    (points as i64 * dpi as i64 / 96) as i32
}

/// The size of the window's drawing area, in real pixels.
pub fn size(window: Window) -> PixelSize {
    let mut rect = RECT::default();
    unsafe { GetClientRect(window.0, &mut rect) }.ok();
    PixelSize {
        width: rect.right.max(0) as u32,
        height: rect.bottom.max(0) as u32,
    }
}

/// Show the window. Until this, nothing appears on screen.
pub fn show(window: Window) {
    crate::sys::timing::mark("window shown");
    if PENDING_MAXIMIZED.with(|pending| pending.replace(false)) {
        // The window was maximized when it last closed; reopen so.
        // The normal rectangle it un-maximizes to is the remembered
        // one, because the window was created at it.
        let _ = unsafe { ShowWindow(window.0, SW_SHOWMAXIMIZED) };
        return;
    }
    // The way the person asked Folio to start (a shortcut set to open
    // maximized, say) is honoured, and the window takes the keyboard.
    let _ = unsafe { ShowWindow(window.0, SW_SHOWDEFAULT) };
}

/// Write the window's placement to the remembered folder, at most
/// once per debounce unless `force` (closing). Best effort always:
/// remembering where the window was must never fail the program.
fn remember_placement(window: Window, force: bool) {
    let folder = PLACEMENT_FOLDER.with(|folder| folder.borrow().clone());
    let Some(folder) = folder else {
        return;
    };
    if !force {
        let now = std::time::Instant::now();
        let recent = PLACEMENT_SAVED.with(|saved| {
            saved
                .get()
                .is_some_and(|at| now.duration_since(at) < std::time::Duration::from_secs(5))
        });
        if recent {
            return;
        }
        PLACEMENT_SAVED.with(|saved| saved.set(Some(now)));
    }
    crate::sys::window_state::capture_and_save(&folder, window);
}

/// Close the window for good. It says so to its owner, then goes away.
pub fn destroy(window: Window) {
    unsafe { DestroyWindow(window.0) }.ok();
}

/// Tell Windows that the window's picture is up to date, so it stops
/// asking to be repainted.
pub fn validated(window: Window) {
    let _ = unsafe { windows::Win32::Graphics::Gdi::ValidateRect(Some(window.0), None) };
}

/// Ask for a message to be delivered when the queue is empty.
pub fn post(window: Window, message: u32) {
    unsafe { PostMessageW(Some(window.0), message, WPARAM(0), LPARAM(0)) }.ok();
}

/// Is the window filling its screen?
pub fn is_maximized(window: Window) -> bool {
    unsafe { IsZoomed(window.0) }.as_bool()
}

/// Close the window from inside a message. `code` becomes the program's
/// exit code.
pub fn quit(code: i32) {
    EXIT.with(|exit| exit.set(code));
    unsafe { PostQuitMessage(code) };
}

/// Open the window and run the message loop until the window closes.
pub fn run(options: &Options, events: &mut dyn Events) -> Result<i32> {
    crate::sys::timing::mark("window run");
    register()?;
    EXIT.with(|exit| exit.set(0));
    DESTROYED.with(|destroyed| destroyed.set(false));
    BUSY.with(|busy| busy.set(0));
    PARKED.with(|parked| parked.borrow_mut().clear());
    MIN_SIZE.with(|min| min.set((options.min_width, options.min_height)));
    PLACEMENT_FOLDER.with(|folder| {
        *folder.borrow_mut() = crate::sys::window_state::automatic_folder();
    });
    PENDING_MAXIMIZED.with(|pending| pending.set(false));
    PLACEMENT_SAVED.with(|saved| saved.set(None));
    // The window opens on the screen the pointer is on, sized for
    // that screen's density — not the primary screen's.
    let units = dpi_of_cursor_screen();

    // Messages that come while the window is being made reach the owner;
    // `opened` itself has the owner to itself.
    let window = {
        OWNER.with(|owner| owner.set(attach(events)));
        let opened = open(options, units);
        OWNER.with(|owner| owner.set(None));
        opened?
    };
    // `opened` runs with the owner attached but busy, so every
    // message Windows sends while it runs is parked and delivered
    // right after, oldest first. This matters most for `show`:
    // reopening maximized sends WM_SIZE synchronously from inside
    // `opened`, and with the owner detached that resize was simply
    // dropped — the swap chain stayed at the normal rectangle's
    // size (960×640 by default) inside a maximized window, drawing
    // cropped into the top-left with black everywhere else.
    let _attached = Attached;
    let owner = attach(events);
    OWNER.with(|slot| slot.set(owner));
    let opened = owner.and_then(|owner| alone(owner, |events| events.opened(window)));
    match opened {
        Some(Ok(())) => {}
        Some(Err(error)) => return Err(error),
        None => {
            return Err(crate::error::Error::new(
                crate::error::Kind::Internal,
                "The window could not be opened.",
            ));
        }
    }
    loop {
        let mut message = MSG::default();
        // Under zero is an error and zero is "quit": both end the loop.
        if unsafe { GetMessageW(&mut message, None, 0, 0) }.0 <= 0 {
            break;
        }
        let _ = unsafe { TranslateMessage(&message) };
        unsafe { DispatchMessageW(&message) };
        if DESTROYED.with(|destroyed| destroyed.get()) {
            break;
        }
        if HWND(message.hwnd.0) == window.0 || message.hwnd.0.is_null() {
            settle(window);
        }
    }
    Ok(EXIT.with(|exit| exit.get()))
}

fn register() -> Result<()> {
    let instance = unsafe { GetModuleHandleW(None) }?;
    // Icon number 1 is the one `build.rs` put into the exe. A program
    // without it (a test, say) gets a window without an icon.
    #[allow(clippy::manual_dangling_ptr)] // MAKEINTRESOURCE(1): the stock icon id
    let icon = unsafe { LoadIconW(Some(HINSTANCE(instance.0)), PCWSTR(1usize as *const u16)) }
        .unwrap_or_default();
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        // Double clicks must be told apart from two single ones.
        style: CS_DBLCLKS,
        lpfnWndProc: Some(procedure),
        hInstance: HINSTANCE(instance.0),
        hIcon: HICON(icon.0),
        hIconSm: HICON(icon.0),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    // The class is registered once per program; a window made later on
    // another thread (a second test, say) finds it there.
    if unsafe { RegisterClassExW(&class) } == 0 {
        let error = crate::sys::com::last_error();
        // A Windows error as a status code: its severity bit, its facility (7), its code.
        let already = HRESULT(0x8007_0000u32 as i32 | ERROR_CLASS_ALREADY_EXISTS.0 as i32);
        if error.code() != already {
            return Err(error.into());
        }
    }
    Ok(())
}

fn open(options: &Options, dpi: u32) -> Result<Window> {
    let instance = unsafe { GetModuleHandleW(None) }?;
    // The remembered place, validated against the screens that exist
    // now, or the usual first place.
    let remembered = PLACEMENT_FOLDER
        .with(|folder| folder.borrow().clone())
        .and_then(|folder| {
            crate::sys::window_state::load(&folder, dpi, options.min_width, options.min_height)
        });
    let place = match remembered {
        Some(placement) => {
            PENDING_MAXIMIZED.with(|pending| pending.set(placement.maximized));
            RECT {
                left: placement.left,
                top: placement.top,
                right: placement.left + placement.width,
                bottom: placement.top + placement.height,
            }
        }
        None => first_place(scale(options.width, dpi), scale(options.height, dpi)),
    };
    let title = crate::sys::com::wide(options.title);
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            place.left,
            place.top,
            place.right - place.left,
            place.bottom - place.top,
            None,
            None,
            Some(HINSTANCE(instance.0)),
            None,
        )
    }?;
    // One pixel of frame at the top is what makes Windows draw the shadow
    // around a window that has no frame of its own.
    unsafe {
        DwmExtendFrameIntoClientArea(
            hwnd,
            &MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 1,
                cyBottomHeight: 0,
            },
        )
    }?;
    Ok(Window(hwnd))
}

/// Where the window first opens: its usual size, but never larger than
/// nine tenths of the screen it opens on (less the taskbar), and centred
/// there, so on a small or highly scaled screen no edge starts off-screen.
fn first_place(width: i32, height: i32) -> RECT {
    let mut area = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    unsafe {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            area = info.rcWork;
        }
    }
    let (area_w, area_h) = (area.right - area.left, area.bottom - area.top);
    let w = width.min(area_w * 9 / 10).max(1);
    let h = height.min(area_h * 9 / 10).max(1);
    let left = area.left + (area_w - w) / 2;
    let top = area.top + (area_h - h) / 2;
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn dpi_of_cursor_screen() -> u32 {
    let (mut x, mut y) = (96u32, 96u32);
    unsafe {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    if x == 0 { 96 } else { x }
}

/// The width of the invisible border by which a mouse can drag a window's
/// edge to resize it.
fn border(dpi: u32) -> POINT {
    unsafe {
        POINT {
            x: GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi),
            y: GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi),
        }
    }
}

/// Where a maximized window may draw: the monitor's work area (the screen
/// less the taskbar). An auto-hidden taskbar leaves the work area the whole
/// screen; one pixel is kept free at its edge so the taskbar can still be
/// called up by the pointer. Falls back to trimming the frame from the
/// proposed rect when the monitor cannot be asked.
fn maximized_area(hwnd: HWND, proposed: RECT) -> RECT {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let mut area = info.rcWork;
            if area == info.rcMonitor {
                if let Some(edge) = autohide_taskbar_edge(info.rcMonitor) {
                    match edge {
                        Edge::Left => area.left += 1,
                        Edge::Top => area.top += 1,
                        Edge::Right => area.right -= 1,
                        Edge::Bottom => area.bottom -= 1,
                    }
                }
            }
            return area;
        }
    }
    let frame = border(dpi(Window(hwnd)));
    RECT {
        left: proposed.left + frame.x,
        top: proposed.top + frame.y,
        right: proposed.right - frame.x,
        bottom: proposed.bottom - frame.y,
    }
}

enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

/// The edge of `monitor` an auto-hidden taskbar waits on, if any.
fn autohide_taskbar_edge(monitor: RECT) -> Option<Edge> {
    use windows::Win32::UI::Shell::{
        ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, ABM_GETSTATE, ABS_AUTOHIDE,
        APPBARDATA, SHAppBarMessage,
    };
    unsafe {
        let mut data = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        if SHAppBarMessage(ABM_GETSTATE, &mut data) as u32 & ABS_AUTOHIDE == 0 {
            return None;
        }
        for (edge, side) in [
            (ABE_BOTTOM, Edge::Bottom),
            (ABE_LEFT, Edge::Left),
            (ABE_TOP, Edge::Top),
            (ABE_RIGHT, Edge::Right),
        ] {
            let mut query = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                uEdge: edge,
                rc: monitor,
                ..Default::default()
            };
            if SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut query) != 0 {
                return Some(side);
            }
        }
    }
    None
}

/// The place the mouse is at, read from a message's `lparam`.
fn screen_point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 as i32) as i16 as i32,
        y: ((lparam.0 >> 16) as i32) as i16 as i32,
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Windows calls with the arguments each function below asks for.
    unsafe {
        match message {
            // The drawing area is the whole window. A maximized window hangs
            // over the screen's edges by the width of its frame on all four
            // sides, top included, so the drawing area is pulled back to the
            // screen's work area: nothing hides past the top of the monitor
            // or under the taskbar. Windows asks in two shapes, by a resize
            // or not.
            WM_NCCALCSIZE => {
                let rect = if wparam.0 != 0 {
                    &mut (*(lparam.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0]
                } else {
                    &mut *(lparam.0 as *mut RECT)
                };
                if IsZoomed(hwnd).as_bool() {
                    *rect = maximized_area(hwnd, *rect);
                }
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let (width, height) = MIN_SIZE.with(|min| min.get());
                let units = dpi(Window(hwnd));
                (*(lparam.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                    x: scale(width, units),
                    y: scale(height, units),
                };
                LRESULT(0)
            }
            // Moving to a screen with another scale: take the size Windows suggests.
            WM_DPICHANGED => {
                let rect = *(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                deliver(hwnd, message, wparam, lparam);
                LRESULT(0)
            }
            // Resizing by the edges is Windows's own; it only needs to be
            // told where the edges are. The owner answers for the title bar.
            WM_NCHITTEST => {
                let point = screen_point(lparam);
                let mut rect = RECT::default();
                _ = GetWindowRect(hwnd, &mut rect);
                let frame = border(dpi(Window(hwnd)));
                let (left, top) = (point.x < rect.left + frame.x, point.y < rect.top + frame.y);
                let (right, bottom) = (
                    point.x >= rect.right - frame.x,
                    point.y >= rect.bottom - frame.y,
                );
                let edge = if IsZoomed(hwnd).as_bool() {
                    None
                } else {
                    match (left, top, right, bottom) {
                        (true, true, _, _) => Some(HTTOPLEFT),
                        (_, true, true, _) => Some(HTTOPRIGHT),
                        (true, _, _, true) => Some(HTBOTTOMLEFT),
                        (_, _, true, true) => Some(HTBOTTOMRIGHT),
                        (true, _, _, _) => Some(HTLEFT),
                        (_, _, true, _) => Some(HTRIGHT),
                        (_, true, _, _) => Some(HTTOP),
                        (_, _, _, true) => Some(HTBOTTOM),
                        _ => None,
                    }
                };
                match edge {
                    Some(edge) => LRESULT(edge as isize),
                    None => {
                        deliver(hwnd, message, wparam, lparam).unwrap_or(LRESULT(HTCLIENT as isize))
                    }
                }
            }
            // The program paints everything itself; nothing is erased first.
            WM_ERASEBKGND => LRESULT(1),
            WM_NCACTIVATE => LRESULT(1),
            WM_WINDOWPOSCHANGED => {
                // Remember the new place, debounced, so a crash or a
                // power cut still reopens near where the window was.
                remember_placement(Window(hwnd), false);
                match deliver(hwnd, message, wparam, lparam) {
                    Some(answer) => answer,
                    None => DefWindowProcW(hwnd, message, wparam, lparam),
                }
            }
            WM_EXITSIZEMOVE => {
                // The trailing edge of the placement debounce: the
                // final place is written when the move/resize ends,
                // not dropped because it landed inside the debounce
                // window — a crash after this reopens here.
                remember_placement(Window(hwnd), true);
                match deliver(hwnd, message, wparam, lparam) {
                    Some(answer) => answer,
                    None => DefWindowProcW(hwnd, message, wparam, lparam),
                }
            }
            WM_DESTROY => {
                DESTROYED.with(|destroyed| destroyed.set(true));
                // The final place, written before the owner hears of
                // the close and while the window still exists.
                remember_placement(Window(hwnd), true);
                deliver(hwnd, message, wparam, lparam);
                let code = EXIT.with(|exit| exit.get());
                PostQuitMessage(code);
                LRESULT(0)
            }
            _ => match deliver(hwnd, message, wparam, lparam) {
                Some(answer) => answer,
                None => DefWindowProcW(hwnd, message, wparam, lparam),
            },
        }
    }
}
