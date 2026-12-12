//! Motion: the small animations that make the window feel alive.
//!
//! Two kinds, both keyed by a number the caller derives from what it draws:
//!
//! - **Springs** ([`Motion::to`]) ease a value toward a target every frame
//!   (hover glows, card lifts, the view switch's sliding highlight). There
//!   is no start or end to track; the value simply follows its target.
//! - **Transitions** ([`Motion::enter`]) run once from 0 to 1 when a token
//!   changes (a dialog opening, a menu appearing, the note list refilling).
//!
//! Everything honours Windows' "Show animations" setting through
//! [`crate::ui::anim::enabled`]: with motion off, every value is already at
//! its end. While anything still moves, [`Motion::moving`] is true and the
//! app keeps a 60 Hz frame timer running; when everything rests the timer
//! stops, so an idle window costs nothing.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use crate::ui::anim::{self, Ease};
use crate::ui::geom::Rect;

/// Half-lives, in milliseconds, for the spring values.
pub mod half {
    /// Hover in and out on buttons, rows and cards.
    pub const HOVER: f32 = 45.0;
    /// Pressed-state feedback: quick.
    pub const PRESS: f32 = 25.0;
    /// Things that slide (the view switch highlight, checkboxes).
    pub const SLIDE: f32 = 55.0;
}

/// Durations, in milliseconds, for the one-shot transitions.
pub mod dur {
    pub const DIALOG: f32 = 220.0;
    pub const MENU: f32 = 150.0;
    pub const TOAST: f32 = 240.0;
    pub const LIST: f32 = 260.0;
    /// Extra delay per list row, so cards arrive one after another.
    pub const STAGGER: f32 = 28.0;
    pub const PANE: f32 = 200.0;
}

struct Entry {
    value: f32,
    used: bool,
}

struct Transition {
    token: u64,
    started: Instant,
    used: bool,
}

pub struct Motion {
    springs: HashMap<u64, Entry>,
    transitions: HashMap<u64, Transition>,
    last: Option<Instant>,
    now: Instant,
    dt_ms: f32,
    moving: bool,
}

impl Default for Motion {
    fn default() -> Motion {
        Motion::new()
    }
}

impl Motion {
    pub fn new() -> Motion {
        Motion {
            springs: HashMap::new(),
            transitions: HashMap::new(),
            last: None,
            now: Instant::now(),
            dt_ms: 16.0,
            moving: false,
        }
    }

    /// Start a frame: measure the time since the last one. A long pause
    /// (the window sat idle) counts as one ordinary frame, so a hover that
    /// begins after a rest still eases in rather than jumping.
    pub fn begin(&mut self) {
        let now = Instant::now();
        self.dt_ms = match self.last {
            Some(last) => (now.duration_since(last).as_secs_f32() * 1000.0).clamp(1.0, 34.0),
            None => 16.0,
        };
        self.last = Some(now);
        self.now = now;
        self.moving = false;
        for entry in self.springs.values_mut() {
            entry.used = false;
        }
        for transition in self.transitions.values_mut() {
            transition.used = false;
        }
    }

    /// End a frame: forget values nothing asked for, so the tables stay
    /// the size of what is on screen.
    pub fn end(&mut self) {
        self.springs.retain(|_, entry| entry.used);
        self.transitions.retain(|_, transition| transition.used);
    }

    /// Is anything still on its way? The app keeps frames coming while so.
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// Ask for another frame: something time-based (a fading toast) is
    /// still changing even though no spring or transition says so.
    pub fn hold(&mut self) {
        if anim::enabled() {
            self.moving = true;
        }
    }

    /// A spring: ease the value at `key` toward `target`. A key seen for the
    /// first time starts at its target.
    pub fn to(&mut self, key: u64, target: f32, half_life_ms: f32) -> f32 {
        let dt = self.dt_ms;
        let entry = self.springs.entry(key).or_insert(Entry {
            value: target,
            used: true,
        });
        entry.used = true;
        let next = anim::approach(entry.value, target, dt, half_life_ms);
        entry.value = next;
        if (next - target).abs() > 0.01 {
            self.moving = true;
        }
        next
    }

    /// Like [`to`](Self::to), but a key seen for the first time starts at
    /// `from` instead of at its target.
    pub fn to_from(&mut self, key: u64, from: f32, target: f32, half_life_ms: f32) -> f32 {
        self.springs.entry(key).or_insert(Entry {
            value: from,
            used: true,
        });
        self.to(key, target, half_life_ms)
    }

    /// A transition: 0 when `token` changes for `key`, rising to 1 over
    /// `duration_ms` after `delay_ms`, eased. A key seen for the first time
    /// starts at 0, so a thing that appears always arrives.
    pub fn enter(
        &mut self,
        key: u64,
        token: u64,
        duration_ms: f32,
        delay_ms: f32,
        ease: Ease,
    ) -> f32 {
        let now = self.now;
        let transition = self.transitions.entry(key).or_insert(Transition {
            token,
            started: now,
            used: true,
        });
        transition.used = true;
        if transition.token != token {
            transition.token = token;
            transition.started = now;
        }
        if !anim::enabled() || duration_ms <= 0.0 {
            return 1.0;
        }
        let passed = now.duration_since(transition.started).as_secs_f32() * 1000.0 - delay_ms;
        let t = (passed / duration_ms).clamp(0.0, 1.0);
        if t < 1.0 {
            self.moving = true;
        }
        ease.at(t)
    }
}

/// A key for a thing drawn at `rect`, tagged so two kinds of control at
/// one place never share a value.
pub fn key(tag: &str, rect: Rect) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tag.hash(&mut hasher);
    (rect.x.round() as i32).hash(&mut hasher);
    (rect.y.round() as i32).hash(&mut hasher);
    (rect.width.round() as i32).hash(&mut hasher);
    (rect.height.round() as i32).hash(&mut hasher);
    hasher.finish()
}

/// A key for anything hashable.
pub fn key_of(tag: &str, value: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tag.hash(&mut hasher);
    value.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_starts_at_its_target_and_rests_there() {
        anim::set_enabled(Some(true));
        let mut motion = Motion::new();
        motion.begin();
        assert_eq!(motion.to(1, 0.0, half::HOVER), 0.0);
        assert!(!motion.moving());
        motion.end();
        anim::set_enabled(None);
    }

    #[test]
    fn a_spring_moves_toward_a_new_target_and_says_so() {
        anim::set_enabled(Some(true));
        let mut motion = Motion::new();
        motion.begin();
        motion.to(1, 0.0, half::HOVER);
        motion.end();
        motion.begin();
        let value = motion.to(1, 1.0, half::HOVER);
        assert!(value > 0.0 && value < 1.0);
        assert!(motion.moving());
        anim::set_enabled(None);
    }

    #[test]
    fn unused_values_are_forgotten() {
        let mut motion = Motion::new();
        motion.begin();
        motion.to(7, 1.0, half::HOVER);
        motion.end();
        motion.begin();
        motion.end();
        assert!(motion.springs.is_empty());
    }

    #[test]
    fn a_transition_restarts_when_its_token_changes() {
        anim::set_enabled(Some(true));
        let mut motion = Motion::new();
        motion.begin();
        assert_eq!(motion.enter(1, 10, 200.0, 0.0, Ease::Linear), 0.0);
        assert!(motion.moving());
        anim::set_enabled(Some(false));
        assert_eq!(motion.enter(1, 11, 200.0, 0.0, Ease::Linear), 1.0);
        anim::set_enabled(None);
    }

    #[test]
    fn keys_differ_by_tag_and_place() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(0.0, 12.0, 10.0, 10.0);
        assert_ne!(key("button", a), key("button", b));
        assert_ne!(key("button", a), key("card", a));
        assert_eq!(key("button", a), key("button", a));
    }
}
