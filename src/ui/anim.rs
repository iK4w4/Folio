//! Easing curves and the switch that turns all motion off.
//!
//! Every animation stops when the person has turned "Show animations in
//! Windows" off (`SPI_GETCLIENTAREAANIMATION`, the native twin of reduced
//! motion). [`enabled`] reads that setting once and caches it; the app calls
//! [`refresh`] when Windows says settings changed.

use std::sync::atomic::{AtomicI8, Ordering};

/// -1 = not read yet, 0 = off, 1 = on.
static ENABLED: AtomicI8 = AtomicI8::new(-1);

thread_local! {
    /// A test's own answer, which no other test thread can see.
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Are animations on? Read from Windows once, then cached.
pub fn enabled() -> bool {
    if let Some(forced) = FORCED.with(|f| f.get()) {
        return forced;
    }
    match ENABLED.load(Ordering::Relaxed) {
        0 => false,
        1 => true,
        _ => refresh(),
    }
}

/// Read the Windows setting again (after a settings-change message) and
/// answer with the fresh value.
pub fn refresh() -> bool {
    let on = read_setting();
    ENABLED.store(if on { 1 } else { 0 }, Ordering::Relaxed);
    on
}

/// Force the answer on this thread, for tests. `None` goes back to
/// reading Windows.
pub fn set_enabled(forced: Option<bool>) {
    FORCED.with(|f| f.set(forced));
}

#[cfg(windows)]
fn read_setting() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::BOOL;
    let mut on = BOOL(1);
    // SAFETY: the call writes one BOOL through the pointer we hand it.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut BOOL as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    // If the call itself fails, keep motion: it is the app's normal look,
    // and a failed read is not a person asking for stillness.
    ok.is_err() || on.as_bool()
}

#[cfg(not(windows))]
fn read_setting() -> bool {
    true
}

/// How a value travels from its start to its end. `t` is 0..=1 of the way
/// through the time; the answer is how much of the distance is covered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ease {
    Linear,
    /// Fast out of the gate, settling in — menus and dialogs.
    OutCubic,
    /// Slow, fast, slow — fades and slides.
    InOutCubic,
    /// A soft overshoot past the end and back, like the note cards' spring.
    OutBack,
}

impl Ease {
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::OutCubic => 1.0 - (1.0 - t).powi(3),
            Ease::InOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Ease::OutBack => {
                // The usual back-out constant; overshoots by about 10%.
                const C: f32 = 1.70158;
                let u = t - 1.0;
                1.0 + (C + 1.0) * u * u * u + C * u * u
            }
        }
    }
}

/// Move `current` toward `target` by the share of the remaining distance a
/// frame of `dt_ms` should cover (a half-life of `half_life_ms`). This is
/// the hover feel: no start or end to bookkeep, just ease toward the goal
/// every frame. Snaps the last hair so it can rest exactly.
pub fn approach(current: f32, target: f32, dt_ms: f32, half_life_ms: f32) -> f32 {
    if !enabled() || half_life_ms <= 0.0 {
        return target;
    }
    if (target - current).abs() < 0.01 {
        return target;
    }
    let share = 1.0 - 0.5f32.powf(dt_ms.max(0.0) / half_life_ms);
    current + (target - current) * share
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easings_start_and_end_where_they_should() {
        for ease in [
            Ease::Linear,
            Ease::OutCubic,
            Ease::InOutCubic,
            Ease::OutBack,
        ] {
            assert!(ease.at(0.0).abs() < 1e-6, "{ease:?} at 0");
            assert!((ease.at(1.0) - 1.0).abs() < 1e-6, "{ease:?} at 1");
            assert_eq!(ease.at(-1.0), ease.at(0.0));
            assert_eq!(ease.at(2.0), ease.at(1.0));
        }
        assert!(Ease::OutCubic.at(0.5) > 0.5, "fast out of the gate");
        assert!((Ease::InOutCubic.at(0.5) - 0.5).abs() < 1e-6);
        assert!(Ease::OutBack.at(0.8) > 1.0, "the spring overshoots");
    }

    #[test]
    fn with_animation_off_a_value_is_already_there() {
        set_enabled(Some(false));
        assert_eq!(approach(0.0, 5.0, 16.0, 60.0), 5.0);
        set_enabled(None);
    }

    #[test]
    fn approach_covers_half_the_distance_in_its_half_life() {
        set_enabled(Some(true));
        let halfway = approach(0.0, 10.0, 60.0, 60.0);
        assert!((halfway - 5.0).abs() < 1e-4);
        assert_eq!(approach(9.9995, 10.0, 16.0, 60.0), 10.0, "snaps to rest");
        set_enabled(None);
    }
}
