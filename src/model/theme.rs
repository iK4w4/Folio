//! The 17 palettes and every colour derived from them.
//!
//! Ported function for function from 1.1.0 `src/lib/themes.ts`: a palette
//! is six colours in stack order, and [`Theme::derive`] turns a palette,
//! a mode and a glassiness into the full token set. Every token that
//! carries text is derived to a contrast target, not mixed at a fixed
//! ratio: [`Rgb::ensure_contrast`] steps HSL lightness until the colour
//! clears WCAG 4.5:1 against the worst surface it sits on.
//!
//! One 2.0.0 fix on top: the pin colour. 1.1.0 always drew
//! the pin in a fixed amber `#f59e0b`, close to invisible on the pale
//! cards of light palettes; here it is that same amber stepped until it
//! keeps at least 3:1 on every text surface.

/// A colour with an alpha channel. Opaque colours have `a == 255`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

pub const BLACK: Rgb = Rgb::rgb(0, 0, 0);
pub const WHITE: Rgb = Rgb::rgb(255, 255, 255);

fn round_channel(x: f64) -> u8 {
    x.round().clamp(0.0, 255.0) as u8
}

impl Rgb {
    #[allow(clippy::wrong_self_convention, clippy::self_named_constructors)]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgb {
        Rgb { r, g, b, a }
    }

    /// Parse `#rgb` or `#rrggbb` (the `#` optional). Anything else is
    /// black, so a bad stored value never poisons the derivation —
    /// 1.1.0's hexToRgb fallback.
    pub fn from_hex(hex: &str) -> Rgb {
        let h = hex.trim().trim_start_matches('#');
        let expanded: String = if h.len() == 3 {
            h.chars().flat_map(|c| [c, c]).collect()
        } else {
            h.to_string()
        };
        if expanded.len() != 6 || !expanded.bytes().all(|b| b.is_ascii_hexdigit()) {
            return BLACK;
        }
        let n = u32::from_str_radix(&expanded, 16).unwrap_or(0);
        Rgb::rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
    }

    /// `#rrggbb`, lowercase, alpha not included (1.1.0's rgbToHex).
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Linear mix in sRGB: `t == 0` is self, `t == 1` is `other`
    /// (1.1.0's mixHex; alpha mixes too).
    pub fn mix(self, other: Rgb, t: f64) -> Rgb {
        let m = |x: u8, y: u8| round_channel(f64::from(x) + (f64::from(y) - f64::from(x)) * t);
        Rgb::rgba(
            m(self.r, other.r),
            m(self.g, other.g),
            m(self.b, other.b),
            m(self.a, other.a),
        )
    }

    /// The same colour at `alpha` (0.0–1.0), 1.1.0's hexToRgba.
    pub fn fade(self, alpha: f64) -> Rgb {
        Rgb {
            a: round_channel(alpha.clamp(0.0, 1.0) * 255.0),
            ..self
        }
    }

    /// This colour composited over a solid `under` (compositeOver).
    pub fn composite_over(self, under: Rgb) -> Rgb {
        let a = f64::from(self.a) / 255.0;
        let m = |x: u8, y: u8| round_channel(f64::from(x) * a + f64::from(y) * (1.0 - a));
        Rgb::rgb(m(self.r, under.r), m(self.g, under.g), m(self.b, under.b))
    }

    /// WCAG relative luminance, 0–1. Alpha is ignored, as in 1.1.0.
    pub fn luminance(self) -> f64 {
        let lin = |v: u8| {
            let s = f64::from(v) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// WCAG contrast ratio, 1–21.
    pub fn contrast(self, other: Rgb) -> f64 {
        let (la, lb) = (self.luminance(), other.luminance());
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// Euclidean distance in sRGB space, 0–441.
    pub fn distance(self, other: Rgb) -> f64 {
        let d = |x: u8, y: u8| f64::from(x) - f64::from(y);
        (d(self.r, other.r).powi(2) + d(self.g, other.g).powi(2) + d(self.b, other.b).powi(2))
            .sqrt()
    }

    fn to_hsl(self) -> (f64, f64, f64) {
        let r = f64::from(self.r) / 255.0;
        let g = f64::from(self.g) / 255.0;
        let b = f64::from(self.b) / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        if max == min {
            return (0.0, 0.0, l);
        }
        let d = max - min;
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let h = if max == r {
            ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
        } else if max == g {
            ((b - r) / d + 2.0) / 6.0
        } else {
            ((r - g) / d + 4.0) / 6.0
        };
        (h, s, l)
    }

    fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
        let f = |n: f64| {
            let k = (n + h * 12.0) % 12.0;
            let a = s * l.min(1.0 - l);
            let c = l - a * (-1.0f64).max((k - 3.0).min(9.0 - k).min(1.0));
            round_channel(255.0 * c)
        };
        Rgb::rgb(f(0.0), f(8.0), f(4.0))
    }

    /// Step HSL lightness by 1% at a time, away from the background's
    /// luminance (hue and saturation kept), until `target` contrast
    /// against `bg` clears. If the range runs out, pure black or
    /// white, whichever reads better.
    pub fn ensure_contrast(self, bg: Rgb, target: f64) -> Rgb {
        if self.contrast(bg) >= target {
            return self;
        }
        let (h, s, l) = self.to_hsl();
        let dir = if self.luminance() >= bg.luminance() {
            1.0
        } else {
            -1.0
        };
        for i in 1..=100 {
            let nl = (l + dir * f64::from(i) * 0.01).clamp(0.0, 1.0);
            let candidate = Rgb::from_hsl(h, s, nl);
            if candidate.contrast(bg) >= target {
                return candidate;
            }
            if nl == 0.0 || nl == 1.0 {
                break;
            }
        }
        if BLACK.contrast(bg) >= WHITE.contrast(bg) {
            BLACK
        } else {
            WHITE
        }
    }

    /// [`Rgb::ensure_contrast`] against several backgrounds at
    /// once: the result clears `target` on every one of them, or
    /// is the best the lightness range can do. Stepping away from
    /// the single worst background is not enough when the set
    /// straddles the colour — that step can walk into another
    /// background — so the whole lightness range is searched,
    /// nearest the original first.
    pub fn ensure_contrast_multi(self, bgs: &[Rgb], target: f64) -> Rgb {
        let clears = |c: Rgb| bgs.iter().all(|&b| c.contrast(b) >= target);
        if clears(self) {
            return self;
        }
        // The common case keeps the colour the worst-background
        // step already chose, when it clears the whole set.
        let mut worst = bgs.first().copied().unwrap_or(BLACK);
        let mut worst_ratio = f64::INFINITY;
        for &b in bgs {
            let r = self.contrast(b);
            if r < worst_ratio {
                worst_ratio = r;
                worst = b;
            }
        }
        let stepped = self.ensure_contrast(worst, target);
        if clears(stepped) {
            return stepped;
        }
        let (h, s, l) = self.to_hsl();
        let mut best = stepped;
        let mut best_worst = bgs
            .iter()
            .map(|&b| stepped.contrast(b))
            .fold(f64::INFINITY, f64::min);
        for i in 1..=100 {
            for dir in [1.0, -1.0] {
                let nl = (l + dir * f64::from(i) * 0.01).clamp(0.0, 1.0);
                let candidate = Rgb::from_hsl(h, s, nl);
                if clears(candidate) {
                    return candidate;
                }
                let candidate_worst = bgs
                    .iter()
                    .map(|&b| candidate.contrast(b))
                    .fold(f64::INFINITY, f64::min);
                if candidate_worst > best_worst {
                    best_worst = candidate_worst;
                    best = candidate;
                }
            }
        }
        best
    }
}

/// Black or white text for a background, by actual contrast ratio.
fn best_text_on(bg: Rgb) -> Rgb {
    if bg.contrast(WHITE) >= bg.contrast(BLACK) {
        WHITE
    } else {
        BLACK
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Dark,
    Light,
}

impl Mode {
    pub fn from_setting(s: &str) -> Mode {
        if s.eq_ignore_ascii_case("light") {
            Mode::Light
        } else {
            Mode::Dark
        }
    }
}

/// One palette: six slots in stack order. Slot 6 is a second accent in
/// six palettes and a slate in the other ten; a slate palette uses
/// slot 3 as its second accent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub slots: [Rgb; 6],
    pub second_accent_slot6: bool,
}

pub const PALETTES: [Palette; 17] = [
    Palette {
        id: "forest",
        name: "Forest",
        slots: [
            Rgb::rgb(0x0F, 0x1F, 0x17),
            Rgb::rgb(0x1E, 0x3A, 0x2E),
            Rgb::rgb(0x3E, 0x5A, 0x3F),
            Rgb::rgb(0x6B, 0x7F, 0x67),
            Rgb::rgb(0xC7, 0xCB, 0xB8),
            Rgb::rgb(0x3D, 0x43, 0x37),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "ember",
        name: "Amber Navy",
        slots: [
            Rgb::rgb(0x0B, 0x13, 0x2B),
            Rgb::rgb(0x1C, 0x25, 0x41),
            Rgb::rgb(0x3A, 0x50, 0x6B),
            Rgb::rgb(0x5B, 0xC0, 0xDE),
            Rgb::rgb(0xF4, 0xD6, 0xB0),
            Rgb::rgb(0xD9, 0x77, 0x06),
        ],
        second_accent_slot6: true,
    },
    Palette {
        id: "sage",
        name: "Sage Gold",
        slots: [
            Rgb::rgb(0x0B, 0x0F, 0x0D),
            Rgb::rgb(0x1F, 0x2A, 0x1F),
            Rgb::rgb(0x3E, 0x5A, 0x3F),
            Rgb::rgb(0x8C, 0xA9, 0x8C),
            Rgb::rgb(0xD9, 0xC7, 0xA3),
            Rgb::rgb(0xB0, 0x8D, 0x57),
        ],
        second_accent_slot6: true,
    },
    Palette {
        id: "lagoon",
        name: "Lagoon",
        slots: [
            Rgb::rgb(0x0A, 0x0F, 0x14),
            Rgb::rgb(0x0F, 0x3D, 0x3E),
            Rgb::rgb(0x2E, 0x6F, 0x73),
            Rgb::rgb(0x7F, 0xB3, 0xB8),
            Rgb::rgb(0xEA, 0xDC, 0xC8),
            Rgb::rgb(0xC6, 0x60, 0x1F),
        ],
        second_accent_slot6: true,
    },
    Palette {
        id: "ultraviolet",
        name: "Ultraviolet",
        slots: [
            Rgb::rgb(0x1A, 0x0F, 0x2E),
            Rgb::rgb(0x3B, 0x1B, 0x4F),
            Rgb::rgb(0x7A, 0x2E, 0x6F),
            Rgb::rgb(0xD6, 0x59, 0x8F),
            Rgb::rgb(0xF4, 0xD7, 0xD4),
            Rgb::rgb(0xFF, 0x6B, 0x6B),
        ],
        second_accent_slot6: true,
    },
    Palette {
        id: "indigo",
        name: "Indigo Amber",
        slots: [
            Rgb::rgb(0x1A, 0x1A, 0x1F),
            Rgb::rgb(0x2D, 0x2B, 0x55),
            Rgb::rgb(0x6A, 0x5A, 0xCD),
            Rgb::rgb(0xA6, 0x78, 0xB9),
            Rgb::rgb(0xF0, 0xD9, 0xB5),
            Rgb::rgb(0xF4, 0xA6, 0x2A),
        ],
        second_accent_slot6: true,
    },
    Palette {
        id: "graphite",
        name: "Graphite Pink",
        slots: [
            Rgb::rgb(0x12, 0x12, 0x12),
            Rgb::rgb(0x1F, 0x29, 0x37),
            Rgb::rgb(0x33, 0x41, 0x55),
            Rgb::rgb(0x64, 0x74, 0x8B),
            Rgb::rgb(0xF1, 0xF5, 0xF9),
            Rgb::rgb(0xEC, 0x48, 0x99),
        ],
        second_accent_slot6: true,
    },
    Palette {
        id: "violet",
        name: "Violet",
        slots: [
            Rgb::rgb(0x0E, 0x0B, 0x1D),
            Rgb::rgb(0x2A, 0x1E, 0x4D),
            Rgb::rgb(0x5A, 0x3B, 0x8C),
            Rgb::rgb(0x8B, 0x7C, 0xC7),
            Rgb::rgb(0xC9, 0xC2, 0xE3),
            Rgb::rgb(0x3A, 0x3A, 0x52),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "bronze",
        name: "Bronze",
        slots: [
            Rgb::rgb(0x1A, 0x12, 0x0E),
            Rgb::rgb(0x3A, 0x24, 0x18),
            Rgb::rgb(0x6B, 0x4A, 0x2E),
            Rgb::rgb(0xA8, 0x84, 0x62),
            Rgb::rgb(0xD5, 0xC4, 0xAE),
            Rgb::rgb(0x4A, 0x4A, 0x46),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "teal",
        name: "Deep Teal",
        slots: [
            Rgb::rgb(0x0B, 0x3D, 0x3B),
            Rgb::rgb(0x0E, 0x68, 0x60),
            Rgb::rgb(0x14, 0xB8, 0xA6),
            Rgb::rgb(0x99, 0xF6, 0xE4),
            Rgb::rgb(0xE6, 0xFF, 0xFB),
            Rgb::rgb(0xC0, 0xFB, 0xF0),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "mist",
        name: "Mist Slate",
        slots: [
            Rgb::rgb(0x19, 0x1D, 0x23),
            Rgb::rgb(0x2F, 0x3A, 0x41),
            Rgb::rgb(0x57, 0x70, 0x7A),
            Rgb::rgb(0x7B, 0x91, 0x9C),
            Rgb::rgb(0x98, 0x9D, 0xAA),
            Rgb::rgb(0xC5, 0xBA, 0xC4),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "lavender",
        name: "Lavender",
        slots: [
            Rgb::rgb(0x0D, 0x0B, 0x2D),
            Rgb::rgb(0x28, 0x21, 0x77),
            Rgb::rgb(0x5B, 0x4B, 0xFF),
            Rgb::rgb(0xA7, 0x8B, 0xFA),
            Rgb::rgb(0xE6, 0xE0, 0xFF),
            Rgb::rgb(0xC7, 0xB6, 0xFD),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "royal",
        name: "Royal Blue",
        slots: [
            Rgb::rgb(0x0B, 0x1F, 0x3B),
            Rgb::rgb(0x14, 0x37, 0x79),
            Rgb::rgb(0x25, 0x63, 0xEB),
            Rgb::rgb(0x60, 0xA5, 0xFA),
            Rgb::rgb(0xDB, 0xEA, 0xFE),
            Rgb::rgb(0x9E, 0xC8, 0xFC),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "tangerine",
        name: "Tangerine",
        slots: [
            Rgb::rgb(0x1F, 0x1D, 0x2B),
            Rgb::rgb(0x6D, 0x3E, 0x1C),
            Rgb::rgb(0xFF, 0x7A, 0x00),
            Rgb::rgb(0xFF, 0xA9, 0x4D),
            Rgb::rgb(0xFF, 0xE4, 0xC7),
            Rgb::rgb(0xFF, 0xC7, 0x8A),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "amethyst",
        name: "Amethyst",
        slots: [
            Rgb::rgb(0x5B, 0x21, 0xB6),
            Rgb::rgb(0x6C, 0x36, 0xCC),
            Rgb::rgb(0x8B, 0x5C, 0xF6),
            Rgb::rgb(0xC7, 0xB3, 0xFF),
            Rgb::rgb(0xED, 0xE9, 0xFE),
            Rgb::rgb(0xDA, 0xCE, 0xFF),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "rose",
        name: "Rose",
        slots: [
            Rgb::rgb(0x6D, 0x0D, 0x3F),
            Rgb::rgb(0x99, 0x22, 0x5F),
            Rgb::rgb(0xEC, 0x48, 0x99),
            Rgb::rgb(0xF9, 0xA8, 0xD4),
            Rgb::rgb(0xFC, 0xE7, 0xF3),
            Rgb::rgb(0xFB, 0xC8, 0xE4),
        ],
        second_accent_slot6: false,
    },
    Palette {
        id: "emerald",
        name: "Emerald",
        slots: [
            Rgb::rgb(0x03, 0x0A, 0x05),
            Rgb::rgb(0x0A, 0x1F, 0x12),
            Rgb::rgb(0x16, 0xA3, 0x4A),
            Rgb::rgb(0x4A, 0xDE, 0x80),
            Rgb::rgb(0xDC, 0xFC, 0xE7),
            Rgb::rgb(0xA3, 0xE6, 0x35),
        ],
        second_accent_slot6: true,
    },
];

/// The palette with this id; the default palette for an unknown id.
pub fn palette(id: &str) -> &'static Palette {
    PALETTES.iter().find(|p| p.id == id).unwrap_or_else(|| {
        PALETTES
            .iter()
            .find(|p| p.id == "tangerine")
            .expect("default palette exists")
    })
}

impl Palette {
    fn second_accent(self) -> Rgb {
        if self.second_accent_slot6 {
            self.slots[5]
        } else {
            self.slots[2]
        }
    }
}

/// The accent button is a gradient (accent to second accent) with one
/// text colour on top, so the text must clear 4.5:1 against both ends.
/// Pick the better of white/black by its worse end; if it still fails
/// an end, step that end toward the opposite pole in 2% mixes. The
/// stepped ends become the theme's accent tokens.
fn gradient_pair(accent_in: Rgb, accent2_in: Rgb) -> (Rgb, Rgb, Rgb) {
    let mut text = WHITE;
    let mut best_min = -1.0;
    for candidate in [WHITE, BLACK] {
        let min = candidate
            .contrast(accent_in)
            .min(candidate.contrast(accent2_in));
        if min > best_min {
            best_min = min;
            text = candidate;
        }
    }
    let (mut accent, mut accent2) = (accent_in, accent2_in);
    if best_min >= 4.5 {
        return (accent, accent2, text);
    }
    let pole = if text == WHITE { BLACK } else { WHITE };
    for i in 1..=50 {
        let t = f64::from(i) * 0.02;
        if text.contrast(accent) < 4.5 {
            accent = accent_in.mix(pole, t);
        }
        if text.contrast(accent2) < 4.5 {
            accent2 = accent2_in.mix(pole, t);
        }
        if text.contrast(accent) >= 4.5 && text.contrast(accent2) >= 4.5 {
            break;
        }
    }
    (accent, accent2, text)
}

/// The minimum sRGB distance the function colour must keep from the
/// keyword colour; exact inequality is not enough (in Mist the two
/// landed one channel step apart — the same perceived colour).
const CODE_FN_MIN_DISTANCE: f64 = 24.0;

/// The code-function colour, guaranteed distinct from the keyword
/// colour: normally the second accent stepped to 4.5:1, else slot 4
/// stepped, else the hue walked in 12 steps.
fn code_fn_color(accent2: Rgb, slot4: Rgb, surface: Rgb, code_keyword: Rgb) -> Rgb {
    let far_enough = |c: Rgb| c.distance(code_keyword) >= CODE_FN_MIN_DISTANCE;
    let mut function = accent2.ensure_contrast(surface, 4.5);
    if far_enough(function) {
        return function;
    }
    function = slot4.ensure_contrast(surface, 4.5);
    if far_enough(function) {
        return function;
    }
    let (h, s, l) = accent2.to_hsl();
    for i in 1..=12 {
        function =
            Rgb::from_hsl((h + f64::from(i) / 12.0) % 1.0, s, l).ensure_contrast(surface, 4.5);
        if far_enough(function) {
            return function;
        }
    }
    function
}

/// Glass surface alpha for a glassiness setting (0–100). Piecewise:
/// 0 is exactly 1.0 (Solid means solid), 70 is the classic per-mode
/// value (0.62 dark / 0.55 light), 100 is 0.45 / 0.40.
pub fn glass_alpha(mode: Mode, glassiness: i32) -> f64 {
    let g = f64::from(glassiness.clamp(0, 100));
    let (classic, full) = match mode {
        Mode::Dark => (0.62, 0.45),
        Mode::Light => (0.55, 0.40),
    };
    if g <= 70.0 {
        1.0 - (1.0 - classic) * (g / 70.0)
    } else {
        classic - (classic - full) * ((g - 70.0) / 30.0)
    }
}

/// Strong glass (menus, modals): 1.0 at glassiness 0, 0.84 at 70,
/// 0.72 at 100.
pub fn glass_strong_alpha(glassiness: i32) -> f64 {
    let g = f64::from(glassiness.clamp(0, 100));
    if g <= 70.0 {
        1.0 - (1.0 - 0.84) * (g / 70.0)
    } else {
        0.84 - (0.84 - 0.72) * ((g - 70.0) / 30.0)
    }
}

struct GlassTokens {
    glass: Rgb,
    glass_strong: Rgb,
    glass_solid: Rgb,
    glass_border: Rgb,
    glass_highlight: Rgb,
    aurora_a: Rgb,
    aurora_b: Rgb,
}

fn glass_tokens(palette: &Palette, mode: Mode, glassiness: i32) -> GlassTokens {
    let [s1, s2, s3, s4, s5, _] = palette.slots;
    let accent2 = palette.second_accent();
    let alpha = glass_alpha(mode, glassiness);
    let strong_alpha = glass_strong_alpha(glassiness);
    match mode {
        Mode::Dark => {
            let fill = s1.mix(s2, 0.3);
            GlassTokens {
                glass: fill.fade(alpha),
                glass_strong: s1.mix(s2, 0.55).fade(strong_alpha),
                glass_solid: fill,
                glass_border: s5.fade(0.28),
                glass_highlight: s5.fade(0.10),
                aurora_a: s4.fade(0.16),
                aurora_b: accent2.fade(0.14),
            }
        }
        Mode::Light => {
            let fill = s5.mix(WHITE, 0.55);
            GlassTokens {
                glass: fill.fade(alpha),
                glass_strong: fill.fade(strong_alpha),
                glass_solid: fill,
                glass_border: s1.fade(0.22),
                glass_highlight: WHITE.fade(0.75),
                aurora_a: s3.fade(0.12),
                aurora_b: accent2.fade(0.10),
            }
        }
    }
}

/// The full-frost modal composite over one scrimmed underlay: the
/// glass-strong fill at glassiness 100 over a 50%-black scrim.
fn modal_surface_over(palette: &Palette, mode: Mode, underlay: Rgb) -> Rgb {
    let scrimmed = underlay.mix(BLACK, 0.5);
    glass_tokens(palette, mode, 100)
        .glass_strong
        .composite_over(scrimmed)
}

/// The effective background of a modal at full frost over the app
/// background. Text tokens step against it too, which covers every
/// glassiness at or below 100.
pub fn modal_effective_surface(palette: &Palette, mode: Mode) -> Rgb {
    let [s1, _, _, _, s5, _] = palette.slots;
    let bg = match mode {
        Mode::Dark => s1,
        Mode::Light => s5.mix(WHITE, 0.3),
    };
    modal_surface_over(palette, mode, bg)
}

/// The same composite over a raised underlay — the worst case for
/// some palettes, so the text tokens step against it too.
pub fn modal_effective_surface_over_raised(palette: &Palette, mode: Mode) -> Rgb {
    let [s1, s2, _, _, s5, _] = palette.slots;
    let raised = match mode {
        Mode::Dark => s1.mix(s2, 0.5),
        Mode::Light => s5.mix(WHITE, 0.12),
    };
    modal_surface_over(palette, mode, raised)
}

/// The glass-strong fill as a solid colour: the surface a modal
/// presents at glassiness 0.
pub fn glass_strong_fill(palette: &Palette, mode: Mode) -> Rgb {
    glass_tokens(palette, mode, 0)
        .glass_strong
        .composite_over(BLACK)
}

/// Selection colours, guaranteed readable. Dark mode keeps the wash
/// (accent mixed into bg) only when it clears 4.5:1 against the text;
/// otherwise — and always in light mode — a solid accent darkened in
/// 5% steps until the better of black/white clears 4.5:1 on it.
fn selection_pair(mode: Mode, bg: Rgb, accent: Rgb, text: Rgb, on_accent: Rgb) -> (Rgb, Rgb) {
    if mode == Mode::Dark {
        let wash = bg.mix(accent, 0.45);
        if wash.contrast(text) >= 4.5 {
            return (wash, text);
        }
    }
    let mut selection = accent;
    let mut selection_text = on_accent;
    let mut d = 0.0;
    while d <= 1.0 {
        selection = accent.mix(BLACK, d);
        selection_text = best_text_on(selection);
        if selection.contrast(selection_text) >= 4.5 {
            break;
        }
        d += 0.05;
    }
    (selection, selection_text)
}

/// A translucent highlight (editor selection, find matches) over
/// `surface`, at the strongest alpha up to `cap` that keeps `text`
/// at 4.5:1 on the composite. A fixed alpha washed the words out
/// in palettes whose accent sits near the text colour; stepping
/// the alpha down keeps the tint visible and the text readable.
pub fn highlight_fill(base: Rgb, cap: f64, surface: Rgb, text: Rgb) -> Rgb {
    let mut alpha = cap.clamp(0.0, 1.0);
    while alpha > 0.0 {
        let fill = base.fade(alpha);
        if text.contrast(fill.composite_over(surface)) >= 4.5 {
            return fill;
        }
        alpha -= 0.01;
    }
    base.fade(0.0)
}

/// A solid button fill under the pointer: hover and press step
/// away from the text colour's pole (darker under white text,
/// lighter under black), so the change is visible and the text
/// contrast only grows. Stepping toward white on hover and black
/// on press, as before, broke 4.5:1 on whichever state moved
/// toward the text.
pub fn state_fill(
    base: Rgb,
    text_on: Rgb,
    hover: f32,
    press: f32,
    hover_amt: f64,
    press_amt: f64,
) -> Rgb {
    let pole = if text_on.luminance() >= 0.18 {
        BLACK
    } else {
        WHITE
    };
    let h = f64::from(hover.clamp(0.0, 1.0));
    let p = f64::from(press.clamp(0.0, 1.0));
    base.mix(pole, hover_amt * h * (1.0 - p) + press_amt * p)
}

/// The full token set for one palette, mode and glassiness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub bg: Rgb,
    /// 1.1.0's `--surface`: slot 1 in dark, bg in light.
    pub surface: Rgb,
    pub raised: Rgb,
    pub border: Rgb,
    /// The 25% text-over-bg mix, stepped to ~3:1 on bg and raised.
    pub border_strong: Rgb,
    pub text: Rgb,
    pub muted: Rgb,
    pub faint: Rgb,
    pub accent: Rgb,
    pub accent2: Rgb,
    /// The accent stepped to clear 4.5:1 as text on every text
    /// surface (1.1.0's accentTextColor) — links and labels.
    pub accent_text: Rgb,
    /// Text on the accent gradient (1.1.0's accentText): black or
    /// white, clearing 4.5:1 on both gradient ends.
    pub on_accent: Rgb,
    /// The accent stepped to 3:1 on every text surface, for focus
    /// rings and selection indicators.
    pub ring: Rgb,
    pub danger: Rgb,
    pub danger_text: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    pub shadow: Rgb,
    /// The code-block background: mix(bg, raised, 0.85).
    pub code_bg: Rgb,
    pub code_keyword: Rgb,
    pub code_string: Rgb,
    pub code_number: Rgb,
    pub code_comment: Rgb,
    pub code_function: Rgb,
    pub selection: Rgb,
    pub selection_text: Rgb,
    /// The pin amber, stepped to at least 3:1 on every text surface.
    pub pin: Rgb,
    pub glass: Rgb,
    pub glass_strong: Rgb,
    pub glass_solid: Rgb,
    /// Note-card borders at rest, under the pointer, and chosen.
    /// Solid colours stepped to a guaranteed contrast against every
    /// surface a card can sit on, so a resting card never loses its
    /// edge (the translucent glass border alone was too faint, and
    /// resting cards once had no border at all).
    pub card_border: Rgb,
    pub card_border_hover: Rgb,
    pub card_border_selected: Rgb,
    pub glass_border: Rgb,
    pub glass_highlight: Rgb,
    pub aurora_a: Rgb,
    pub aurora_b: Rgb,
}

impl Theme {
    pub fn derive(palette: &Palette, mode: Mode, glassiness: i32) -> Theme {
        let [s1, s2, s3, s4, s5, _] = palette.slots;
        let raw_accent2 = palette.second_accent();
        let glass = glass_tokens(palette, mode, glassiness);

        let (
            bg,
            text_seed,
            raised,
            accent_seed,
            muted_seed,
            faint_seed,
            border_seed,
            surface,
            danger_seed,
            ok_seed,
            warn_seed,
            shadow_alpha,
        ) = match mode {
            Mode::Dark => (
                s1,
                s5,
                s1.mix(s2, 0.5),
                s4,
                // Secondary text leans to the text colour, not the accent,
                // so a preview line never reads as a link. Faint is the
                // same calm mix taken further toward the background —
                // never the accent, which made timestamps and counts
                // read as links too. Both are stepped to 4.5:1 below.
                s5.mix(s1, 0.32),
                s5.mix(s1, 0.44),
                s1.mix(s5, 0.14),
                s1,
                Rgb::from_hex("#f87171"),
                Rgb::from_hex("#4ade80"),
                Rgb::from_hex("#fbbf24"),
                0.25,
            ),
            Mode::Light => {
                let bg = s5.mix(WHITE, 0.3);
                (
                    bg,
                    s1,
                    s5.mix(WHITE, 0.12),
                    s3,
                    s1.mix(bg, 0.30),
                    s1.mix(bg, 0.42),
                    s1.mix(bg, 0.82),
                    bg,
                    Rgb::from_hex("#dc2626"),
                    Rgb::from_hex("#16a34a"),
                    Rgb::from_hex("#d97706"),
                    0.18,
                )
            }
        };

        let (accent, accent2, on_accent) = gradient_pair(accent_seed, raw_accent2);
        // The surfaces text actually sits on: bg, raised cards, solid
        // glass, the modal surfaces, and the tinted fills composite
        // states paint under text (a chosen choice button at its
        // strongest tint, which also covers tag chips and chosen
        // cards; the quick-switcher's active row; a hovered menu
        // row; a danger-ghost button). Every text token steps
        // against the worst of the whole set, so no state can wash
        // its words out.
        let modal = modal_effective_surface(palette, mode);
        let strong_fill = glass_strong_fill(palette, mode);
        let mut text_surfaces = vec![
            bg,
            raised,
            glass.glass_solid,
            modal,
            modal_effective_surface_over_raised(palette, mode),
            strong_fill,
            glass.glass_solid.mix(accent, 0.26),
            modal.mix(accent, 0.20),
            strong_fill.mix(accent, 0.14),
            glass.glass_solid.mix(danger_seed, 0.20),
            modal.mix(danger_seed, 0.15),
            strong_fill.mix(danger_seed, 0.12),
        ];
        // The danger tint is painted with the stepped danger, not
        // the seed: step once, rebuild the tint surfaces from the
        // result, and step again against those.
        let danger_first = danger_seed.ensure_contrast_multi(&text_surfaces, 4.5);
        let tint_at = text_surfaces.len() - 3;
        text_surfaces[tint_at] = glass.glass_solid.mix(danger_first, 0.20);
        text_surfaces[tint_at + 1] = modal.mix(danger_first, 0.15);
        text_surfaces[tint_at + 2] = strong_fill.mix(danger_first, 0.12);
        let danger = danger_seed.ensure_contrast_multi(&text_surfaces, 4.5);
        // The main text colour steps too: unstepped it fell under
        // 4.5:1 on the tinted fills in the palest palettes.
        let text = text_seed.ensure_contrast_multi(&text_surfaces, 4.5);
        // Dividers in the plain border colour were near-invisible
        // in most palettes; floor it like the card border.
        let border = border_seed.ensure_contrast_multi(
            &[bg, raised, glass.glass_solid, surface, modal, strong_fill],
            1.45,
        );
        let ok = ok_seed.ensure_contrast_multi(&text_surfaces, 4.5);
        let warn = warn_seed.ensure_contrast_multi(&text_surfaces, 4.5);
        let faint = faint_seed.ensure_contrast_multi(&text_surfaces, 4.5);
        // Syntax colours render only inside code blocks, on code_bg.
        let code_bg = bg.mix(raised, 0.85);
        let code_keyword = accent.ensure_contrast(code_bg, 4.5);
        let (selection, selection_text) = selection_pair(mode, bg, accent, text, on_accent);
        let ring = accent.ensure_contrast_multi(&text_surfaces, 3.0);
        // A card's fill and the sidebar panel behind it are the same
        // solid glass, so the border is the only thing that says
        // where the card ends. Each state is a solid colour with a
        // contrast floor against the card fill and everything the
        // card can sit on: quiet at rest, clearer under the pointer,
        // accent when chosen.
        let card_surfaces = [glass.glass_solid, bg, raised, surface];
        let card_border = border.ensure_contrast_multi(&card_surfaces, 1.45);
        // Each state at least as strong as the one before it on
        // the card fill: the floored plain border can already sit
        // past the hover floor, and a chosen card must never read
        // weaker than a hovered one.
        let hover_floor = 1.9f64.max(card_border.contrast(glass.glass_solid));
        let card_border_hover = card_border
            .mix(ring, 0.45)
            .ensure_contrast_multi(&card_surfaces, hover_floor);
        let selected_floor = 2.4f64.max(card_border_hover.contrast(glass.glass_solid));
        let card_border_selected = ring
            .mix(glass.glass_solid, 0.28)
            .ensure_contrast_multi(&card_surfaces, selected_floor);

        Theme {
            bg,
            surface,
            raised,
            border,
            border_strong: bg.mix(text, 0.25).ensure_contrast_multi(&[bg, raised], 3.0),
            text,
            muted: muted_seed.ensure_contrast_multi(&text_surfaces, 4.5),
            faint,
            accent,
            accent2,
            accent_text: accent.ensure_contrast_multi(&text_surfaces, 4.5),
            on_accent,
            ring,
            danger,
            danger_text: best_text_on(danger),
            ok,
            warn,
            shadow: accent.fade(shadow_alpha),
            code_bg,
            code_keyword,
            code_string: ok.ensure_contrast(code_bg, 4.5),
            code_number: warn.ensure_contrast(code_bg, 4.5),
            code_comment: faint_seed.ensure_contrast(code_bg, 4.5),
            code_function: code_fn_color(accent2, s4, code_bg, code_keyword),
            selection,
            selection_text,
            pin: Rgb::from_hex("#f59e0b").ensure_contrast_multi(&text_surfaces, 3.0),
            glass: glass.glass,
            glass_strong: glass.glass_strong,
            glass_solid: glass.glass_solid,
            card_border,
            card_border_hover,
            card_border_selected,
            glass_border: glass.glass_border,
            glass_highlight: glass.glass_highlight,
            aurora_a: glass.aurora_a,
            aurora_b: glass.aurora_b,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from themes.test.ts (548 tests). Name mapping: the vitest
    // name "theme derivation contrast guarantees <Palette> (<mode>)
    // <check>" is sanitised to a Rust ident by lower-casing and
    // replacing each run of non-alphanumerics with one underscore
    // (so "4.5:1" becomes "4_5_1", "~3:1" becomes "3_1"). The 17
    // checks per palette/mode are the original assertions, in the
    // original order, driven by `check` below; glassiness is the
    // original default 70.

    fn ge(fg: Rgb, bg: Rgb, target: f64, what: &str) {
        assert!(
            fg.contrast(bg) >= target,
            "{what}: {} on {} is {:.3}:1, want >= {target}",
            fg.hex(),
            bg.hex(),
            fg.contrast(bg)
        );
    }

    fn check(palette_id: &str, mode: Mode, which: usize) {
        let palette = palette(palette_id);
        let t = Theme::derive(palette, mode, 70);
        let modal = modal_effective_surface(palette, mode);
        let modal_raised = modal_effective_surface_over_raised(palette, mode);
        let strong_fill = glass_strong_fill(palette, mode);
        match which {
            0 => {
                ge(t.text, t.bg, 4.5, "text on bg");
                ge(t.muted, t.bg, 4.5, "muted on bg");
                ge(t.faint, t.bg, 4.5, "faint on bg");
            }
            1 => {
                ge(t.on_accent, t.accent, 4.5, "accent button text on accent");
                ge(t.on_accent, t.accent2, 4.5, "accent button text on accent2");
            }
            2 => ge(t.accent_text, t.bg, 4.5, "accent-as-text on bg"),
            3 => {
                ge(t.danger, t.bg, 4.5, "danger on bg");
                ge(t.ok, t.bg, 4.5, "ok on bg");
                ge(t.warn, t.bg, 4.5, "warn on bg");
                assert_ne!(t.danger.hex(), t.warn.hex());
                assert_ne!(t.danger.hex(), t.ok.hex());
            }
            4 => {
                for surface in [t.raised, t.glass_solid, modal, modal_raised, strong_fill] {
                    ge(t.danger, surface, 4.5, "danger on modal surface");
                    ge(t.ok, surface, 4.5, "ok on modal surface");
                    ge(t.warn, surface, 4.5, "warn on modal surface");
                }
            }
            5 => ge(t.danger_text, t.danger, 4.5, "danger button text"),
            6 => ge(t.selection_text, t.selection, 4.5, "selection pair"),
            7 => {
                for code in [
                    t.code_keyword,
                    t.code_string,
                    t.code_number,
                    t.code_comment,
                    t.code_function,
                ] {
                    ge(code, t.bg, 4.5, "code colour on bg");
                }
            }
            8 => {
                for surface in [t.raised, t.glass_solid] {
                    ge(t.muted, surface, 4.5, "muted on raised/glass");
                    ge(t.faint, surface, 4.5, "faint on raised/glass");
                }
            }
            9 => {
                let pre_bg = t.bg.mix(t.raised, 0.85);
                assert_eq!(pre_bg, t.code_bg);
                for code in [
                    t.code_keyword,
                    t.code_string,
                    t.code_number,
                    t.code_comment,
                    t.code_function,
                ] {
                    ge(code, pre_bg, 4.5, "code colour on pre background");
                }
            }
            10 => {
                ge(t.muted, modal, 4.5, "muted on full-frost modal");
                ge(t.faint, modal, 4.5, "faint on full-frost modal");
                ge(
                    t.accent_text,
                    modal,
                    4.5,
                    "accent-as-text on full-frost modal",
                );
            }
            11 => {
                for surface in [modal_raised, strong_fill] {
                    ge(t.muted, surface, 4.5, "muted on raised modal/strong fill");
                    ge(t.faint, surface, 4.5, "faint on raised modal/strong fill");
                    ge(
                        t.accent_text,
                        surface,
                        4.5,
                        "accent-as-text on raised modal",
                    );
                }
            }
            12 => {
                for surface in [t.raised, t.glass_solid] {
                    ge(
                        t.accent_text,
                        surface,
                        4.5,
                        "accent-as-text on raised/glass",
                    );
                }
            }
            13 => {
                ge(t.ring, t.bg, 3.0, "ring on bg");
                ge(t.ring, t.raised, 3.0, "ring on raised");
                ge(t.ring, t.glass_solid, 3.0, "ring on solid glass");
            }
            14 => {
                for surface in [modal, modal_raised, strong_fill] {
                    ge(t.ring, surface, 3.0, "ring on modal surface");
                }
            }
            15 => {
                ge(t.border_strong, t.bg, 2.9, "strong border on bg");
                ge(t.border_strong, t.raised, 2.9, "strong border on raised");
            }
            16 => assert!(
                t.code_keyword.distance(t.code_function) >= 24.0,
                "keyword {} and function {} are {:.1} apart",
                t.code_keyword.hex(),
                t.code_function.hex(),
                t.code_keyword.distance(t.code_function)
            ),
            _ => unreachable!(),
        }
    }

    #[test]
    fn card_borders_stay_visible_in_every_palette_mode_and_state() {
        // Regression: resting note cards had no border at all, and
        // the raised border was translucent glass at 12–16% alpha,
        // so unselected cards dissolved into the sidebar. Every
        // state is now solid with a contrast floor against the card
        // fill and every surface behind it, at any glassiness.
        for palette in &PALETTES {
            for mode in [Mode::Dark, Mode::Light] {
                for glassiness in [0, 70, 100] {
                    let t = Theme::derive(palette, mode, glassiness);
                    for surface in [t.glass_solid, t.bg, t.raised, t.surface] {
                        ge(t.card_border, surface, 1.45, "resting card border");
                        ge(t.card_border_hover, surface, 1.9, "hover card border");
                        ge(t.card_border_selected, surface, 2.4, "chosen card border");
                    }
                    // Panels, menus, dialogs and ghost buttons share
                    // the glass border; composited on the solid
                    // glass it must clear the same floor.
                    ge(
                        t.glass_border.composite_over(t.glass_solid),
                        t.glass_solid,
                        1.45,
                        "glass border on solid glass",
                    );
                    for border in [t.card_border, t.card_border_hover, t.card_border_selected] {
                        assert_eq!(border.a, 255, "{} card border must be solid", palette.id);
                    }
                    // States read in order against the card fill.
                    assert!(
                        t.card_border_hover.contrast(t.glass_solid)
                            >= t.card_border.contrast(t.glass_solid),
                        "{} hover border weaker than resting",
                        palette.id
                    );
                    assert!(
                        t.card_border_selected.contrast(t.glass_solid)
                            >= t.card_border_hover.contrast(t.glass_solid),
                        "{} chosen border weaker than hover",
                        palette.id
                    );
                }
            }
        }
    }

    #[test]
    fn highlights_state_fills_borders_and_tints_stay_readable() {
        for palette in &PALETTES {
            for mode in [Mode::Dark, Mode::Light] {
                for glassiness in [0, 70, 100] {
                    let t = Theme::derive(palette, mode, glassiness);
                    let modal = modal_effective_surface(palette, mode);
                    let strong_fill = glass_strong_fill(palette, mode);
                    // Editor selection/find highlights: text clears
                    // 4.5:1 on the composite, and the tint stays
                    // visible (alpha never capped to nothing).
                    for (base, cap, what) in [
                        (t.accent, 0.45, "selection highlight"),
                        (t.accent, 0.65, "current find highlight"),
                        (t.warn, 0.35, "find highlight"),
                    ] {
                        let fill = highlight_fill(base, cap, t.glass_solid, t.text);
                        assert!(
                            f64::from(fill.a) / 255.0 >= 0.08,
                            "{} {what} capped invisible",
                            palette.id
                        );
                        ge(
                            t.text,
                            fill.composite_over(t.glass_solid),
                            4.5,
                            "text on editor highlight",
                        );
                    }
                    // Accent and danger buttons at rest, hover and
                    // press, on both gradient ends.
                    for (h, p) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.5, 0.5)] {
                        for end in [t.accent, t.accent2] {
                            ge(
                                t.on_accent,
                                state_fill(end, t.on_accent, h, p, 0.10, 0.18),
                                4.5,
                                "accent button text in every state",
                            );
                        }
                        ge(
                            t.danger_text,
                            state_fill(t.danger, t.danger_text, h, p, 0.08, 0.16),
                            4.5,
                            "danger button text in every state",
                        );
                    }
                    // Plain border dividers keep a visible edge.
                    for surface in [t.bg, t.raised, t.glass_solid, t.surface, modal, strong_fill] {
                        ge(t.border, surface, 1.45, "divider border");
                    }
                    // Composite tinted fills under text: chosen
                    // choice/tag/card, quick active row, menu hover,
                    // danger ghost.
                    let accent_text = t.accent_text;
                    for surface in [
                        t.glass_solid.mix(t.accent, 0.26),
                        modal.mix(t.accent, 0.20),
                        strong_fill.mix(t.accent, 0.14),
                    ] {
                        ge(t.text, surface, 4.5, "text on accent tint");
                        ge(accent_text, surface, 4.5, "accent text on accent tint");
                        ge(t.muted, surface, 4.5, "muted on accent tint");
                        ge(t.faint, surface, 4.5, "faint on accent tint");
                    }
                    for surface in [
                        t.glass_solid.mix(t.danger, 0.20),
                        modal.mix(t.danger, 0.15),
                        strong_fill.mix(t.danger, 0.12),
                    ] {
                        ge(t.danger, surface, 4.5, "danger on danger tint");
                        ge(t.text, surface, 4.5, "text on danger tint");
                    }
                }
            }
        }
    }

    #[test]
    fn every_text_token_clears_4_5_on_every_surface_it_sits_on() {
        // The full audit: all 17 palettes, both modes, glassiness
        // 0/70/100, every text token against every surface text is
        // actually painted on — plain, modal, translucent glass over
        // the aurora, field fills, accent/danger tints, code blocks,
        // hover and active-icon fills. Worst measured ratio when
        // this landed: 4.501:1. The focus ring clears 3:1 on the
        // same surfaces.
        for palette in &PALETTES {
            for mode in [Mode::Dark, Mode::Light] {
                for glassiness in [0, 70, 100] {
                    let t = Theme::derive(palette, mode, glassiness);
                    let modal = modal_effective_surface(palette, mode);
                    let strong = glass_strong_fill(palette, mode);
                    let aurora_bg = t.aurora_a.composite_over(t.bg);
                    let aurora2_bg = t.aurora_b.composite_over(t.bg);
                    let surfaces = [
                        t.bg,
                        t.raised,
                        t.glass_solid,
                        modal,
                        modal_effective_surface_over_raised(palette, mode),
                        strong,
                        t.glass.composite_over(t.bg),
                        t.glass.composite_over(aurora_bg),
                        t.glass.composite_over(aurora2_bg),
                        t.glass_strong.composite_over(t.bg),
                        t.glass_strong.composite_over(aurora_bg),
                        t.glass_strong.composite_over(t.raised),
                        // Field fill (placeholder faint, typed text)
                        // over the surfaces a field sits on, and the
                        // search field at its strongest.
                        t.bg.fade(0.4).composite_over(modal),
                        t.bg.fade(0.4).composite_over(t.glass_solid),
                        t.bg.fade(0.4).composite_over(strong),
                        t.bg.fade(0.62).composite_over(t.glass_solid),
                        t.glass_solid.mix(t.accent, 0.26),
                        modal.mix(t.accent, 0.20),
                        t.glass_solid.mix(t.danger, 0.20),
                        t.code_bg,
                        t.raised.mix(t.text, 0.06),
                        t.accent.fade(0.18).composite_over(t.glass_solid),
                    ];
                    for surface in surfaces {
                        for fg in [
                            t.text,
                            t.muted,
                            t.faint,
                            t.accent_text,
                            t.danger,
                            t.ok,
                            t.warn,
                        ] {
                            ge(fg, surface, 4.5, "text token on painted surface");
                        }
                        ge(t.ring, surface, 3.0, "focus ring on painted surface");
                    }
                }
            }
        }
    }

    macro_rules! theme_tests {
        ($palette:expr, $mode:expr, $($name:ident),+ $(,)?) => {
            theme_tests!(@step $palette, $mode, 0usize, $($name),+);
        };
        (@step $palette:expr, $mode:expr, $i:expr, $name:ident) => {
            #[test]
            fn $name() {
                check($palette, $mode, $i);
            }
        };
        (@step $palette:expr, $mode:expr, $i:expr, $name:ident, $($rest:ident),+) => {
            #[test]
            fn $name() {
                check($palette, $mode, $i);
            }
            theme_tests!(@step $palette, $mode, $i + 1, $($rest),+);
        };
    }

    theme_tests!(
        "ember", Mode::Dark,
        theme_derivation_contrast_guarantees_amber_navy_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amber_navy_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_amber_navy_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amber_navy_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_amber_navy_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amber_navy_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_amber_navy_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_amber_navy_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amber_navy_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amber_navy_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_amber_navy_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_amber_navy_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_amber_navy_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amber_navy_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_amber_navy_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amber_navy_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_amber_navy_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "ember", Mode::Light,
        theme_derivation_contrast_guarantees_amber_navy_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amber_navy_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_amber_navy_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amber_navy_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_amber_navy_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amber_navy_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_amber_navy_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_amber_navy_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amber_navy_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amber_navy_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_amber_navy_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_amber_navy_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_amber_navy_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amber_navy_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_amber_navy_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amber_navy_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_amber_navy_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "amethyst", Mode::Dark,
        theme_derivation_contrast_guarantees_amethyst_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amethyst_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_amethyst_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amethyst_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_amethyst_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amethyst_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_amethyst_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_amethyst_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amethyst_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amethyst_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_amethyst_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_amethyst_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_amethyst_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amethyst_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_amethyst_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amethyst_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_amethyst_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "amethyst", Mode::Light,
        theme_derivation_contrast_guarantees_amethyst_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amethyst_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_amethyst_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amethyst_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_amethyst_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amethyst_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_amethyst_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_amethyst_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_amethyst_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amethyst_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_amethyst_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_amethyst_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_amethyst_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_amethyst_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_amethyst_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_amethyst_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_amethyst_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "bronze", Mode::Dark,
        theme_derivation_contrast_guarantees_bronze_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_bronze_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_bronze_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_bronze_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_bronze_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_bronze_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_bronze_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_bronze_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_bronze_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_bronze_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_bronze_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_bronze_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_bronze_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_bronze_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_bronze_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_bronze_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_bronze_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "bronze", Mode::Light,
        theme_derivation_contrast_guarantees_bronze_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_bronze_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_bronze_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_bronze_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_bronze_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_bronze_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_bronze_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_bronze_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_bronze_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_bronze_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_bronze_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_bronze_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_bronze_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_bronze_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_bronze_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_bronze_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_bronze_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "teal", Mode::Dark,
        theme_derivation_contrast_guarantees_deep_teal_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_deep_teal_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_deep_teal_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_deep_teal_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_deep_teal_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_deep_teal_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_deep_teal_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_deep_teal_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_deep_teal_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_deep_teal_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_deep_teal_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_deep_teal_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_deep_teal_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_deep_teal_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_deep_teal_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_deep_teal_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_deep_teal_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "teal", Mode::Light,
        theme_derivation_contrast_guarantees_deep_teal_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_deep_teal_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_deep_teal_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_deep_teal_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_deep_teal_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_deep_teal_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_deep_teal_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_deep_teal_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_deep_teal_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_deep_teal_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_deep_teal_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_deep_teal_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_deep_teal_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_deep_teal_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_deep_teal_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_deep_teal_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_deep_teal_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "forest", Mode::Dark,
        theme_derivation_contrast_guarantees_forest_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_forest_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_forest_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_forest_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_forest_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_forest_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_forest_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_forest_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_forest_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_forest_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_forest_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_forest_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_forest_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_forest_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_forest_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_forest_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_forest_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "emerald", Mode::Dark,
        theme_derivation_contrast_guarantees_emerald_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_emerald_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_emerald_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_emerald_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_emerald_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_emerald_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_emerald_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_emerald_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_emerald_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_emerald_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_emerald_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_emerald_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_emerald_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_emerald_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_emerald_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_emerald_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_emerald_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );

    theme_tests!(
        "forest", Mode::Light,
        theme_derivation_contrast_guarantees_forest_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_forest_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_forest_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_forest_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_forest_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_forest_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_forest_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_forest_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_forest_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_forest_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_forest_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_forest_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_forest_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_forest_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_forest_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_forest_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_forest_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "emerald", Mode::Light,
        theme_derivation_contrast_guarantees_emerald_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_emerald_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_emerald_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_emerald_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_emerald_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_emerald_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_emerald_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_emerald_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_emerald_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_emerald_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_emerald_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_emerald_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_emerald_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_emerald_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_emerald_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_emerald_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_emerald_light_code_keyword_and_function_colors_keep_a_visible_distance
    );

    theme_tests!(
        "graphite", Mode::Dark,
        theme_derivation_contrast_guarantees_graphite_pink_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_graphite_pink_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_graphite_pink_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_graphite_pink_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_graphite_pink_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_graphite_pink_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_graphite_pink_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_graphite_pink_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_graphite_pink_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_graphite_pink_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_graphite_pink_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_graphite_pink_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_graphite_pink_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_graphite_pink_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_graphite_pink_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_graphite_pink_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_graphite_pink_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "graphite", Mode::Light,
        theme_derivation_contrast_guarantees_graphite_pink_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_graphite_pink_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_graphite_pink_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_graphite_pink_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_graphite_pink_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_graphite_pink_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_graphite_pink_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_graphite_pink_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_graphite_pink_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_graphite_pink_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_graphite_pink_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_graphite_pink_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_graphite_pink_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_graphite_pink_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_graphite_pink_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_graphite_pink_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_graphite_pink_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "indigo", Mode::Dark,
        theme_derivation_contrast_guarantees_indigo_amber_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_indigo_amber_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_indigo_amber_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_indigo_amber_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_indigo_amber_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_indigo_amber_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_indigo_amber_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_indigo_amber_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_indigo_amber_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_indigo_amber_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_indigo_amber_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_indigo_amber_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_indigo_amber_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_indigo_amber_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_indigo_amber_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_indigo_amber_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_indigo_amber_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "indigo", Mode::Light,
        theme_derivation_contrast_guarantees_indigo_amber_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_indigo_amber_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_indigo_amber_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_indigo_amber_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_indigo_amber_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_indigo_amber_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_indigo_amber_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_indigo_amber_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_indigo_amber_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_indigo_amber_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_indigo_amber_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_indigo_amber_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_indigo_amber_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_indigo_amber_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_indigo_amber_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_indigo_amber_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_indigo_amber_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "lagoon", Mode::Dark,
        theme_derivation_contrast_guarantees_lagoon_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lagoon_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_lagoon_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lagoon_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_lagoon_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lagoon_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_lagoon_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_lagoon_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lagoon_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lagoon_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_lagoon_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_lagoon_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_lagoon_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lagoon_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_lagoon_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lagoon_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_lagoon_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "lagoon", Mode::Light,
        theme_derivation_contrast_guarantees_lagoon_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lagoon_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_lagoon_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lagoon_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_lagoon_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lagoon_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_lagoon_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_lagoon_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lagoon_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lagoon_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_lagoon_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_lagoon_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_lagoon_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lagoon_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_lagoon_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lagoon_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_lagoon_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "lavender", Mode::Dark,
        theme_derivation_contrast_guarantees_lavender_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lavender_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_lavender_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lavender_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_lavender_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lavender_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_lavender_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_lavender_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lavender_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lavender_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_lavender_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_lavender_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_lavender_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lavender_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_lavender_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lavender_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_lavender_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "lavender", Mode::Light,
        theme_derivation_contrast_guarantees_lavender_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lavender_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_lavender_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lavender_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_lavender_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lavender_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_lavender_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_lavender_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_lavender_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lavender_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_lavender_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_lavender_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_lavender_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_lavender_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_lavender_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_lavender_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_lavender_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "mist", Mode::Dark,
        theme_derivation_contrast_guarantees_mist_slate_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_mist_slate_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_mist_slate_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_mist_slate_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_mist_slate_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_mist_slate_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_mist_slate_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_mist_slate_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_mist_slate_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_mist_slate_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_mist_slate_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_mist_slate_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_mist_slate_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_mist_slate_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_mist_slate_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_mist_slate_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_mist_slate_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "mist", Mode::Light,
        theme_derivation_contrast_guarantees_mist_slate_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_mist_slate_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_mist_slate_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_mist_slate_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_mist_slate_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_mist_slate_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_mist_slate_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_mist_slate_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_mist_slate_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_mist_slate_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_mist_slate_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_mist_slate_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_mist_slate_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_mist_slate_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_mist_slate_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_mist_slate_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_mist_slate_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "rose", Mode::Dark,
        theme_derivation_contrast_guarantees_rose_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_rose_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_rose_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_rose_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_rose_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_rose_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_rose_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_rose_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_rose_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_rose_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_rose_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_rose_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_rose_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_rose_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_rose_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_rose_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_rose_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "rose", Mode::Light,
        theme_derivation_contrast_guarantees_rose_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_rose_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_rose_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_rose_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_rose_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_rose_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_rose_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_rose_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_rose_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_rose_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_rose_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_rose_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_rose_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_rose_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_rose_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_rose_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_rose_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "royal", Mode::Dark,
        theme_derivation_contrast_guarantees_royal_blue_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_royal_blue_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_royal_blue_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_royal_blue_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_royal_blue_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_royal_blue_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_royal_blue_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_royal_blue_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_royal_blue_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_royal_blue_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_royal_blue_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_royal_blue_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_royal_blue_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_royal_blue_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_royal_blue_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_royal_blue_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_royal_blue_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "royal", Mode::Light,
        theme_derivation_contrast_guarantees_royal_blue_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_royal_blue_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_royal_blue_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_royal_blue_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_royal_blue_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_royal_blue_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_royal_blue_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_royal_blue_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_royal_blue_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_royal_blue_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_royal_blue_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_royal_blue_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_royal_blue_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_royal_blue_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_royal_blue_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_royal_blue_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_royal_blue_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "sage", Mode::Dark,
        theme_derivation_contrast_guarantees_sage_gold_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_sage_gold_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_sage_gold_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_sage_gold_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_sage_gold_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_sage_gold_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_sage_gold_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_sage_gold_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_sage_gold_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_sage_gold_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_sage_gold_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_sage_gold_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_sage_gold_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_sage_gold_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_sage_gold_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_sage_gold_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_sage_gold_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "sage", Mode::Light,
        theme_derivation_contrast_guarantees_sage_gold_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_sage_gold_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_sage_gold_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_sage_gold_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_sage_gold_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_sage_gold_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_sage_gold_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_sage_gold_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_sage_gold_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_sage_gold_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_sage_gold_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_sage_gold_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_sage_gold_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_sage_gold_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_sage_gold_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_sage_gold_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_sage_gold_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "tangerine", Mode::Dark,
        theme_derivation_contrast_guarantees_tangerine_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_tangerine_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_tangerine_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_tangerine_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_tangerine_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_tangerine_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_tangerine_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_tangerine_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_tangerine_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_tangerine_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_tangerine_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_tangerine_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_tangerine_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_tangerine_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_tangerine_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_tangerine_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_tangerine_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "tangerine", Mode::Light,
        theme_derivation_contrast_guarantees_tangerine_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_tangerine_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_tangerine_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_tangerine_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_tangerine_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_tangerine_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_tangerine_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_tangerine_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_tangerine_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_tangerine_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_tangerine_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_tangerine_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_tangerine_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_tangerine_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_tangerine_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_tangerine_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_tangerine_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "ultraviolet", Mode::Dark,
        theme_derivation_contrast_guarantees_ultraviolet_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_ultraviolet_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_ultraviolet_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_ultraviolet_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_ultraviolet_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_ultraviolet_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_ultraviolet_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_ultraviolet_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_ultraviolet_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_ultraviolet_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_ultraviolet_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_ultraviolet_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_ultraviolet_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_ultraviolet_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_ultraviolet_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_ultraviolet_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_ultraviolet_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "ultraviolet", Mode::Light,
        theme_derivation_contrast_guarantees_ultraviolet_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_ultraviolet_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_ultraviolet_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_ultraviolet_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_ultraviolet_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_ultraviolet_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_ultraviolet_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_ultraviolet_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_ultraviolet_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_ultraviolet_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_ultraviolet_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_ultraviolet_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_ultraviolet_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_ultraviolet_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_ultraviolet_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_ultraviolet_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_ultraviolet_light_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "violet", Mode::Dark,
        theme_derivation_contrast_guarantees_violet_dark_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_violet_dark_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_violet_dark_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_violet_dark_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_violet_dark_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_violet_dark_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_violet_dark_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_violet_dark_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_violet_dark_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_violet_dark_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_violet_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_violet_dark_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_violet_dark_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_violet_dark_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_violet_dark_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_violet_dark_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_violet_dark_code_keyword_and_function_colors_keep_a_visible_distance
    );
    theme_tests!(
        "violet", Mode::Light,
        theme_derivation_contrast_guarantees_violet_light_text_muted_and_faint_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_violet_light_accent_button_text_clears_4_5_1_on_both_gradient_ends,
        theme_derivation_contrast_guarantees_violet_light_accent_as_text_clears_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_violet_light_danger_ok_and_warn_clear_4_5_1_on_bg_and_differ_from_each_other,
        theme_derivation_contrast_guarantees_violet_light_danger_ok_and_warn_clear_4_5_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_violet_light_danger_button_text_clears_4_5_1_on_danger,
        theme_derivation_contrast_guarantees_violet_light_selection_pair_clears_4_5_1,
        theme_derivation_contrast_guarantees_violet_light_code_colors_clear_4_5_1_on_bg,
        theme_derivation_contrast_guarantees_violet_light_muted_and_faint_clear_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_violet_light_all_five_code_colors_clear_4_5_1_on_the_pre_background_mix,
        theme_derivation_contrast_guarantees_violet_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_full_frost_modal_surface,
        theme_derivation_contrast_guarantees_violet_light_muted_faint_and_accent_as_text_clear_4_5_1_on_the_raised_underlay_modal_and_the_solid_strong_fill,
        theme_derivation_contrast_guarantees_violet_light_accent_as_text_clears_4_5_1_on_raised_and_solid_glass_too,
        theme_derivation_contrast_guarantees_violet_light_focus_ring_clears_3_1_on_bg_raised_and_solid_glass,
        theme_derivation_contrast_guarantees_violet_light_focus_ring_clears_3_1_on_the_modal_surfaces_too,
        theme_derivation_contrast_guarantees_violet_light_strong_border_clears_3_1_on_bg_and_raised,
        theme_derivation_contrast_guarantees_violet_light_code_keyword_and_function_colors_keep_a_visible_distance
    );

    // "glassAlpha is exactly 1.0 at glassiness 0 (Solid means solid)"
    #[test]
    fn glass_alpha_is_exactly_1_0_at_glassiness_0_solid_means_solid() {
        assert_eq!(glass_alpha(Mode::Dark, 0), 1.0);
        assert_eq!(glass_alpha(Mode::Light, 0), 1.0);
    }

    // "glassAlpha hits the classic Folio values at glassiness 70"
    #[test]
    fn glass_alpha_hits_the_classic_folio_values_at_glassiness_70() {
        assert!((glass_alpha(Mode::Dark, 70) - 0.62).abs() < 1e-10);
        assert!((glass_alpha(Mode::Light, 70) - 0.55).abs() < 1e-10);
    }

    // "glassAlpha goes more translucent at glassiness 100 and clamps
    // out-of-range input"
    #[test]
    fn glass_alpha_goes_more_translucent_at_glassiness_100_and_clamps_out_of_range_input() {
        assert!((glass_alpha(Mode::Dark, 100) - 0.45).abs() < 1e-10);
        assert!((glass_alpha(Mode::Light, 100) - 0.40).abs() < 1e-10);
        assert_eq!(glass_alpha(Mode::Dark, -20), 1.0);
        assert!((glass_alpha(Mode::Dark, 140) - 0.45).abs() < 1e-10);
    }

    // "glassAlpha decreases monotonically with glassiness"
    #[test]
    fn glass_alpha_decreases_monotonically_with_glassiness() {
        for mode in [Mode::Dark, Mode::Light] {
            let mut prev = f64::INFINITY;
            for g in (0..=100).step_by(5) {
                let a = glass_alpha(mode, g);
                assert!(a <= prev);
                prev = a;
            }
        }
    }

    /// Extra: the pin keeps 3:1 on the
    /// card surfaces in every palette and mode.
    #[test]
    fn extra_pin_colour_clears_3_to_1_on_card_surfaces() {
        for palette in &PALETTES {
            for mode in [Mode::Dark, Mode::Light] {
                let t = Theme::derive(palette, mode, 70);
                for surface in [t.bg, t.raised, t.glass_solid] {
                    ge(t.pin, surface, 3.0, "pin on card surface");
                }
            }
        }
    }

    #[test]
    fn contrast_multi_clears_straddling_backgrounds() {
        // Black and white straddle any mid colour: stepping away
        // from one walks into the other, so the search has to
        // find the middle that clears both.
        let seed = Rgb::rgb(0x77, 0x77, 0x77);
        let out = seed.ensure_contrast_multi(&[BLACK, WHITE], 3.0);
        assert!(out.contrast(BLACK) >= 3.0, "{out:?} on black");
        assert!(out.contrast(WHITE) >= 3.0, "{out:?} on white");
    }
}
