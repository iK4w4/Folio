//! Where the window was: position, size and maximized state, kept in
//! `folio-window.txt` in the data folder (beside the exe for a
//! portable copy, Documents\Folio for a winget copy, whose exe
//! folder winget deletes on uninstall) and restored next start.
//!
//! A small file of its own rather than a settings field: 2.0.4 does
//! not know the file and ignores it, so going back a version loses
//! nothing but the remembered place, and the settings file's shape
//! (and its recovery copies) stay untouched. The file is plain
//! `key=value` lines a person can read or delete.
//!
//! A saved rectangle is never trusted as-is: it is rescaled from its
//! saved DPI and clamped fully inside a work area that exists now
//! (`pure::Placement::clamped`), so unplugging the monitor Folio
//! lived on cannot strand the window off-screen.

use std::path::{Path, PathBuf};

use crate::model::atomic;

use windows::Win32::Foundation::{LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, SW_SHOWMAXIMIZED, WINDOWPLACEMENT,
};

use crate::sys::pure::Placement;
use crate::sys::window::{self, Window};

/// The file's name in the data folder.
pub const FILE_NAME: &str = "folio-window.txt";

/// The placement file in a data folder.
pub fn path_in(folder: &Path) -> PathBuf {
    folder.join(FILE_NAME)
}

/// The folder whose placement is remembered automatically: the
/// data folder (beside the exe portable, Documents\Folio under
/// winget), and only when the exe really is `Folio.exe`. A test
/// binary or a renamed copy neither reads nor writes the file, so
/// tests keep opening at the size they ask for.
/// `FOLIO_NO_WINDOW_STATE=1` turns remembering off entirely.
pub fn automatic_folder() -> Option<PathBuf> {
    if std::env::var_os("FOLIO_NO_WINDOW_STATE").is_some_and(|value| value != "0") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let name = exe.file_name()?.to_string_lossy();
    if !name.eq_ignore_ascii_case("Folio.exe") {
        return None;
    }
    let exe_folder = crate::model::paths::program_folder().ok()?;
    Some(crate::model::paths::data_folder(
        &exe_folder,
        crate::sys::shell::documents_dir().as_deref(),
    ))
}

/// Load and validate the remembered placement from `folder`, made
/// safe for the screens and DPI that exist now. `min_width` and
/// `min_height` are the window's smallest size in points;
/// `fallback_dpi` is used only when the remembered place is on no
/// screen that exists now. `None` — no file, a malformed file, a
/// read-only folder — means "open the usual way".
pub fn load(
    folder: &Path,
    fallback_dpi: u32,
    min_width: i32,
    min_height: i32,
) -> Option<Placement> {
    let text = std::fs::read_to_string(path_in(folder)).ok()?;
    let saved = Placement::from_text(&text)?;
    // Scale for the screen the window will actually open on, not
    // the screen the pointer happens to be on: with two screens at
    // different scales, cursor-DPI scaling reopened the window at
    // the wrong size in points (and the wrong restore size when
    // maximized). Its monitor gone, the fallback stands.
    let dpi =
        dpi_at(saved.left + saved.width / 2, saved.top + saved.height / 2).unwrap_or(fallback_dpi);
    Some(saved.clamped(
        &work_areas(),
        dpi,
        window::scale(min_width, dpi),
        window::scale(min_height, dpi),
    ))
}

/// The DPI of the screen containing a point, if any screen does.
fn dpi_at(x: i32, y: i32) -> Option<u32> {
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: plain queries; MONITOR_DEFAULTTONULL answers with a
    // null monitor when the point is on no screen.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL);
        if monitor.0.is_null() {
            return None;
        }
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).ok()?;
    }
    (dpi_x != 0).then_some(dpi_x)
}

/// Save `placement` into `folder`, best effort: a folder that cannot
/// be written (read-only) simply forgets, it never fails the close.
/// Written whole in one go; the file is six short lines.
pub fn save(folder: &Path, placement: &Placement) {
    // Save the placement through a staged write: a power cut
    // mid-write leaves the old file intact or the new one whole,
    // never a torn mix the next start must guess at.
    let placement_path = path_in(folder);
    if let Ok(staged) = atomic::stage(
        &placement_path,
        placement.to_text().as_bytes(),
        atomic::RENAME_BUDGET_LOCKED_MS,
    ) {
        let _ = staged.commit();
    }
}

/// Forget the remembered placement.
pub fn forget(folder: &Path) {
    let _ = std::fs::remove_file(path_in(folder));
}

/// The window's placement right now: its normal rectangle (the size
/// it returns to when un-maximized, even while maximized), whether
/// it is maximized, and its screen's DPI. `None` while minimized —
/// a minimized rectangle is not a place to reopen.
pub fn capture(window: Window) -> Option<Placement> {
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: plain call; the structure's length is set as required.
    unsafe { GetWindowPlacement(window.0, &mut placement) }.ok()?;
    if placement.showCmd == windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINIMIZED.0 as u32 {
        return None;
    }
    let rect = placement.rcNormalPosition;
    Some(Placement {
        left: rect.left,
        top: rect.top,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
        maximized: placement.showCmd == SW_SHOWMAXIMIZED.0 as u32 || window::is_maximized(window),
        dpi: window::dpi(window),
    })
}

/// Capture and save in one step, best effort.
pub fn capture_and_save(folder: &Path, window: Window) {
    if let Some(placement) = capture(window) {
        save(folder, &placement);
    }
}

/// Every monitor's work area (the screen less the taskbar), primary
/// first as Windows enumerates them. Empty when enumeration fails.
pub fn work_areas() -> Vec<(i32, i32, i32, i32)> {
    let mut areas: Vec<(i32, i32, i32, i32)> = Vec::new();
    // SAFETY: the callback receives the vector pointer this call
    // passes as its data, and only pushes to it while the call runs.
    unsafe {
        let _ = EnumDisplayMonitors(
            None::<HDC>,
            None,
            Some(collect_area),
            LPARAM(&mut areas as *mut Vec<(i32, i32, i32, i32)> as isize),
        );
    }
    areas
}

unsafe extern "system" fn collect_area(
    monitor: HMONITOR,
    _dc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> windows::core::BOOL {
    // SAFETY: data is the vector pointer `work_areas` passed, alive
    // for the whole enumeration; the monitor handle is Windows's.
    unsafe {
        let areas = &mut *(data.0 as *mut Vec<(i32, i32, i32, i32)>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let area = info.rcWork;
            areas.push((area.left, area.top, area.right, area.bottom));
        }
        windows::core::BOOL(1)
    }
}
