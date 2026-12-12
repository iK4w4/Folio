#![cfg(windows)]

//! The window opens the way Folio's does: no frame of its own, the sizes
//! 1.1.0 has, sharp at the screen's scale, and a message that arrives while
//! the owner is busy waits its turn.

use folio::error::Result;
use folio::sys::window::{self, Events, Options, Window};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, ValidateRect,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowRect, IsWindow, MINMAXINFO, SendMessageW, WM_APP, WM_GETMINMAXINFO,
};

/// Window tests share process-wide state (the class, DPI awareness),
/// so they run one at a time even though the harness runs tests in
/// parallel.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

const OUTER: u32 = WM_APP + 10;
const INNER: u32 = WM_APP + 11;

#[derive(Default)]
struct Probe {
    log: Vec<String>,
    client: (i32, i32),
    window_rect: (i32, i32),
    minimum: POINT,
    dpi: u32,
}

impl Probe {
    fn measure(&mut self, window: Window) {
        self.dpi = window::dpi(window);
        let size = window::size(window);
        self.client = (size.width as i32, size.height as i32);
        let mut rect = RECT::default();
        unsafe { GetWindowRect(window.0, &mut rect) }.unwrap();
        self.window_rect = (rect.right - rect.left, rect.bottom - rect.top);
        let mut info = MINMAXINFO::default();
        unsafe {
            SendMessageW(
                window.0,
                WM_GETMINMAXINFO,
                Some(WPARAM(0)),
                Some(LPARAM(&mut info as *mut MINMAXINFO as isize)),
            )
        };
        self.minimum = info.ptMinTrackSize;
    }
}

impl Events for Probe {
    fn opened(&mut self, window: Window) -> Result<()> {
        self.log.push("opened".into());
        window::post(window, OUTER);
        Ok(())
    }

    fn message(
        &mut self,
        window: Window,
        message: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        match message {
            OUTER => {
                self.log.push("outer-start".into());
                // Sent from inside a handler: it must wait until this one is done.
                unsafe { SendMessageW(window.0, INNER, Some(WPARAM(0)), Some(LPARAM(0))) };
                self.log.push("outer-end".into());
            }
            INNER => self.log.push("inner".into()),
            _ => {}
        }
        None
    }

    fn settled(&mut self, window: Window) {
        unsafe { ValidateRect(Some(window.0), None) }.unwrap();
        if self.log.len() == 4 {
            self.measure(window);
        }
        if self.log.len() >= 4 {
            window::quit(7);
        }
    }
}

#[test]
fn the_window_opens_the_way_folios_does() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    window::sharp_on_every_screen().unwrap();
    let options = Options {
        title: "Folio test",
        width: 960,
        height: 640,
        min_width: 640,
        min_height: 440,
    };
    let mut probe = Probe::default();
    let code = window::run(&options, &mut probe).expect("the window runs");
    assert_eq!(code, 7, "the exit code the owner asked for");

    assert_eq!(
        probe.log,
        ["opened", "outer-start", "outer-end", "inner"],
        "a message sent from inside a handler waits"
    );
    assert!(probe.dpi >= 96);
    let unit = |points: i32| window::scale(points, probe.dpi);
    // The window opens at 960 by 640 points, but never larger than nine
    // tenths of the work area, so a small screen (a build server, say)
    // opens it smaller. Expect exactly that clamped size.
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    assert!(unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool());
    let area = info.rcWork;
    let expected = (
        unit(960).min((area.right - area.left) * 9 / 10),
        unit(640).min((area.bottom - area.top) * 9 / 10),
    );
    assert_eq!(
        probe.client, expected,
        "960 by 640 points, clamped to the screen"
    );
    assert_eq!(
        probe.window_rect, probe.client,
        "the drawing area is the whole window: no frame of its own"
    );
    assert_eq!(
        (probe.minimum.x, probe.minimum.y),
        (unit(640), unit(440)),
        "the smallest size 1.1.0 allows"
    );
}

#[test]
fn a_failure_while_opening_ends_the_program_with_it() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    struct Refusing;
    impl Events for Refusing {
        fn opened(&mut self, _window: Window) -> Result<()> {
            Err(folio::Error::internal("no drawing device"))
        }
        fn message(
            &mut self,
            _window: Window,
            _message: u32,
            _wparam: WPARAM,
            _lparam: LPARAM,
        ) -> Option<LRESULT> {
            None
        }
    }
    let options = Options {
        title: "Folio test",
        width: 640,
        height: 440,
        min_width: 640,
        min_height: 440,
    };
    let error = window::run(&options, &mut Refusing).expect_err("the failure comes back");
    assert_eq!(error.to_string(), "no drawing device");
}

#[test]
fn the_window_is_called_folio_and_is_gone_after_the_run() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    struct Closing(Option<Window>);
    impl Events for Closing {
        fn opened(&mut self, window: Window) -> Result<()> {
            let mut name = [0u16; 64];
            let written = unsafe { GetClassNameW(window.0, &mut name) } as usize;
            assert_eq!(String::from_utf16_lossy(&name[..written]), "FolioWindow");
            assert!(unsafe { IsWindow(Some(window.0)) }.as_bool());
            self.0 = Some(window);
            window::destroy(window);
            Ok(())
        }
        fn message(
            &mut self,
            _window: Window,
            _message: u32,
            _wparam: WPARAM,
            _lparam: LPARAM,
        ) -> Option<LRESULT> {
            None
        }
    }
    let options = Options {
        title: "Folio test",
        width: 640,
        height: 440,
        min_width: 640,
        min_height: 440,
    };
    let mut closing = Closing(None);
    assert_eq!(
        window::run(&options, &mut closing).unwrap(),
        0,
        "closing the window ends the loop"
    );
    let window = closing.0.unwrap();
    assert!(
        !unsafe { IsWindow(Some(window.0)) }.as_bool(),
        "and the window is gone"
    );
}
