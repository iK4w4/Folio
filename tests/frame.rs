#![cfg(windows)]

//! A frame reaches the window: the device, the window's buffers, a drawn
//! frame shown, and its pixels read back.

use folio::error::Result;
use folio::sys::{
    PixelSize,
    gfx::Gfx,
    window::{self, Events, Options, Window},
};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::WM_SIZE;

const GREEN: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 15.0 / 255.0,
    g: 31.0 / 255.0,
    b: 23.0 / 255.0,
    a: 1.0,
};

#[derive(Default)]
struct Frame {
    steps: Vec<String>,
    centre: Option<[u8; 4]>,
    dpi: u32,
    size: PixelSize,
}

impl Events for Frame {
    fn opened(&mut self, window: Window) -> Result<()> {
        folio::sys::com::init().unwrap();
        self.steps.push("opened".into());
        let gfx = Gfx::new().unwrap();
        self.steps.push("device".into());
        let chain = gfx.swap_chain(window, window::size(window)).unwrap();
        self.steps.push("buffers".into());
        (self.dpi, self.size) = (window::dpi(window), window::size(window));
        chain
            .draw(&gfx, self.dpi, |context| unsafe {
                context.Clear(Some(&GREEN))
            })
            .unwrap();
        self.steps.push("drawn".into());
        // Read the frame before it is shown: showing trades the two window
        // buffers, and what is read afterwards is the next one.
        let buffer = chain.buffer().unwrap();
        let pixels = gfx.pixels(&buffer).unwrap();
        let row = (self.size.width * 4) as usize;
        let at = (self.size.height as usize / 2) * row + (self.size.width as usize / 2) * 4;
        self.centre = Some([pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]);
        chain.present().unwrap();
        self.steps.push("shown".into());
        window::quit(0);
        Ok(())
    }

    fn message(
        &mut self,
        _window: Window,
        message: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        if message == WM_SIZE {
            return Some(LRESULT(0));
        }
        None
    }
}

#[test]
fn a_frame_reaches_the_window() {
    window::sharp_on_every_screen().unwrap();
    let options = Options {
        title: "Folio test",
        width: 640,
        height: 440,
        min_width: 640,
        min_height: 440,
    };
    let mut frame = Frame::default();
    window::run(&options, &mut frame).expect("the window runs");
    assert_eq!(
        frame.steps,
        ["opened", "device", "buffers", "drawn", "shown"],
        "every step of the first frame"
    );
    // 640 by 440 points, clamped to nine tenths of the work area on a
    // small screen (a build server, say), as the window opens.
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    assert!(unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool());
    let area = info.rcWork;
    assert_eq!(
        frame.size,
        PixelSize {
            width: window::scale(640, frame.dpi).min((area.right - area.left) * 9 / 10) as u32,
            height: window::scale(440, frame.dpi).min((area.bottom - area.top) * 9 / 10) as u32
        }
    );
    assert_eq!(
        frame.centre,
        Some([23, 31, 15, 255]),
        "the middle of the frame is the Forest background, dark"
    );
}
