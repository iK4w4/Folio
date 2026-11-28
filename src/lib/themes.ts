// Folio theme system.
//
// A palette is six hexes in stack order. deriveTheme() turns a palette + mode
// (dark/light) into the full design-token set, and deriveGlassTokens() builds
// the frosted-glass material from the same slots — one mapping, so themes
// cannot drift apart.
//
// Folio role mapping (slots, top → bottom of the source cards):
// slot 1 deep base → dark surface; light-mode ink
// slot 2 raised   → dark raised-family
// slot 3 mid      → fills; light accent
// slot 4 accent-lt→ dark accent
// slot 5 pale     → dark text; light-mode surface tint
// slot 6 dual     → accent-2 (orange/gold/coral/pink) in six stacks,
//                    a slate in the other ten. Slot 6 is ONLY accent-2.
//
// Contrast contract (revamp): every token that carries text is DERIVED TO A
// TARGET, not mixed at a fixed ratio. ensureContrast() steps a color's HSL
// lightness until it clears WCAG 4.5:1 against the background it sits on —
// the same ratio-targeted idea selectionPair() always used, generalized to
// muted / faint / accent-as-text / danger / ok / warn. danger / ok / warn
// each derive from their own standing hue (red / green / amber), stepped
// per palette + mode; danger is never aliased to slot 6 again (in Amber
// Navy the old alias made danger and warn the identical hex).
//
// Button gradient: accentText must clear 4.5:1 against BOTH gradient ends
// (accent and accent-2). gradientPair() picks the better of pure white /
// pure black text; if neither clears both ends, the failing end is stepped
// a few percent toward the opposite pole (darkened for white text,
// lightened for black text) — the minimum amount that makes the text pass.
// The stepped ends become the theme's accent / accent-2 tokens, so there is
// still exactly one source of truth per color.

import { PaletteId } from '../types/note';

interface FolioPalette {
  id: PaletteId;
  name: string;
  slots: [string, string, string, string, string, string];
  slot6: 'accent2' | 'slate';
}

export const PALETTES: FolioPalette[] = [
  { id: 'forest', name: 'Forest', slots: ['#0F1F17', '#1E3A2E', '#3E5A3F', '#6B7F67', '#C7CBB8', '#3D4337'], slot6: 'slate' },
  { id: 'ember', name: 'Amber Navy', slots: ['#0B132B', '#1C2541', '#3A506B', '#5BC0DE', '#F4D6B0', '#D97706'], slot6: 'accent2' },
  { id: 'sage', name: 'Sage Gold', slots: ['#0B0F0D', '#1F2A1F', '#3E5A3F', '#8CA98C', '#D9C7A3', '#B08D57'], slot6: 'accent2' },
  { id: 'lagoon', name: 'Lagoon', slots: ['#0A0F14', '#0F3D3E', '#2E6F73', '#7FB3B8', '#EADCC8', '#C6601F'], slot6: 'accent2' },
  { id: 'ultraviolet', name: 'Ultraviolet', slots: ['#1A0F2E', '#3B1B4F', '#7A2E6F', '#D6598F', '#F4D7D4', '#FF6B6B'], slot6: 'accent2' },
  { id: 'indigo', name: 'Indigo Amber', slots: ['#1A1A1F', '#2D2B55', '#6A5ACD', '#A678B9', '#F0D9B5', '#F4A62A'], slot6: 'accent2' },
  { id: 'graphite', name: 'Graphite Pink', slots: ['#121212', '#1F2937', '#334155', '#64748B', '#F1F5F9', '#EC4899'], slot6: 'accent2' },
  { id: 'violet', name: 'Violet', slots: ['#0E0B1D', '#2A1E4D', '#5A3B8C', '#8B7CC7', '#C9C2E3', '#3A3A52'], slot6: 'slate' },
  { id: 'bronze', name: 'Bronze', slots: ['#1A120E', '#3A2418', '#6B4A2E', '#A88462', '#D5C4AE', '#4A4A46'], slot6: 'slate' },
  { id: 'teal', name: 'Deep Teal', slots: ['#0B3D3B', '#0E6860', '#14B8A6', '#99F6E4', '#E6FFFB', '#C0FBF0'], slot6: 'slate' },
  { id: 'mist', name: 'Mist Slate', slots: ['#191D23', '#2F3A41', '#57707A', '#7B919C', '#989DAA', '#C5BAC4'], slot6: 'slate' },
  { id: 'lavender', name: 'Lavender', slots: ['#0D0B2D', '#282177', '#5B4BFF', '#A78BFA', '#E6E0FF', '#C7B6FD'], slot6: 'slate' },
  { id: 'royal', name: 'Royal Blue', slots: ['#0B1F3B', '#143779', '#2563EB', '#60A5FA', '#DBEAFE', '#9EC8FC'], slot6: 'slate' },
  { id: 'tangerine', name: 'Tangerine', slots: ['#1F1D2B', '#6D3E1C', '#FF7A00', '#FFA94D', '#FFE4C7', '#FFC78A'], slot6: 'slate' },
  { id: 'amethyst', name: 'Amethyst', slots: ['#5B21B6', '#6C36CC', '#8B5CF6', '#C7B3FF', '#EDE9FE', '#DACEFF'], slot6: 'slate' },
  { id: 'rose', name: 'Rose', slots: ['#6D0D3F', '#99225F', '#EC4899', '#F9A8D4', '#FCE7F3', '#FBC8E4'], slot6: 'slate' },
];

// Forest is the first entry in PALETTES and the fallback when a stored
// palette id is unknown — one definition, referenced, never copied.
function paletteById(id: string): FolioPalette {
  const found = PALETTES.find((p) => p.id === id);
  if (!found) {
    console.warn(`Unknown palette id "${id}", falling back to Forest.`);
    return PALETTES[0] as FolioPalette;
  }
  return found;
}

// --- color helpers ---------------------------------------------------------

function hexToRgb(hex: string): [number, number, number] {
  const h = hex.replace('#', '').trim();
  const v = h.length === 3 ? h.split('').map((c) => c + c).join('') : h;
  if (!/^[0-9a-fA-F]{6}$/.test(v)) {
    // Never emit NaN into CSS vars; fall back to black.
    return [0, 0, 0];
  }
  const n = parseInt(v, 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function rgbToHex(r: number, g: number, b: number): string {
  const c = (x: number) => Math.max(0, Math.min(255, Math.round(x))).toString(16).padStart(2, '0');
  return `#${c(r)}${c(g)}${c(b)}`;
}

/** Linear mix of two hex colors: t=0 → a, t=1 → b. */
function mixHex(a: string, b: string, t: number): string {
  const [r1, g1, b1] = hexToRgb(a);
  const [r2, g2, b2] = hexToRgb(b);
  return rgbToHex(r1 + (r2 - r1) * t, g1 + (g2 - g1) * t, b1 + (b2 - b1) * t);
}

/** Relative luminance (0–1) for a contrast pick. */
function luminance(hex: string): number {
  const rgb = hexToRgb(hex);
  const r = rgb[0] ?? 0, g = rgb[1] ?? 0, b = rgb[2] ?? 0;
  const lin = (v: number) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** Contrast ratio 1–21 between two hex colors (WCAG). */
export function contrastRatio(a: string, b: string): number {
  const la = luminance(a);
  const lb = luminance(b);
  const [hi, lo] = la >= lb ? [la, lb] : [lb, la];
  return (hi + 0.05) / (lo + 0.05);
}

/** Hex → HSL (h, s, l each 0–1). */
function hexToHsl(hex: string): [number, number, number] {
  const [r8, g8, b8] = hexToRgb(hex);
  const r = r8 / 255, g = g8 / 255, b = b8 / 255;
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h: number;
  if (max === r) h = ((g - b) / d + (g < b ? 6 : 0)) / 6;
  else if (max === g) h = ((b - r) / d + 2) / 6;
  else h = ((r - g) / d + 4) / 6;
  return [h, s, l];
}

/** HSL (each 0–1) → hex. */
function hslToHex(h: number, s: number, l: number): string {
  const f = (n: number) => {
    const k = (n + h * 12) % 12;
    const a = s * Math.min(l, 1 - l);
    const c = l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return Math.round(255 * c);
  };
  return rgbToHex(f(0), f(8), f(4));
}

/**
 * Step a foreground color's HSL lightness (hue and saturation preserved)
 * until it clears `target` contrast against `bg`. The step direction is
 * away from the background's luminance — a pale color on a dark ground
 * gets lighter, an ink on a pale ground gets darker. If the lightness
 * range runs out first (only possible against a mid-luminance ground),
 * fall back to pure black or white, whichever reads better — for any
 * background, one of the two always clears 4.5:1.
 */
/**
 * ensureContrast against the WORST of several backgrounds: the one the
 * color reads worst on is the binding constraint, so stepping against
 * it (toward the pole that reads better there) lifts the color on the
 * whole set. Used for muted/faint text, which sits on bg, raised
 * cards and solid glass alike.
 */
export function ensureContrastMulti(fg: string, bgs: readonly string[], target: number): string {
  let worst = bgs[0]!;
  let worstRatio = Infinity;
  for (const b of bgs) {
    const r = contrastRatio(fg, b);
    if (r < worstRatio) {
      worstRatio = r;
      worst = b;
    }
  }
  return ensureContrast(fg, worst, target);
}

export function ensureContrast(fg: string, bg: string, target: number): string {
  if (contrastRatio(fg, bg) >= target) return fg;
  const [h, s, l] = hexToHsl(fg);
  const dir = luminance(fg) >= luminance(bg) ? 1 : -1;
  for (let i = 1; i <= 100; i++) {
    const nl = Math.min(1, Math.max(0, l + dir * i * 0.01));
    const candidate = hslToHex(h, s, nl);
    if (contrastRatio(candidate, bg) >= target) return candidate;
    if (nl === 0 || nl === 1) break;
  }
  return contrastRatio('#000000', bg) >= contrastRatio('#ffffff', bg) ? '#000000' : '#ffffff';
}

/**
 * Pick black or white text for a background by actual contrast ratio.
 * The candidates are the two poles: for any background, one of them
 * always clears 4.5:1, which a fixed "ink" hex cannot promise (the old
 * candidate was Forest's slot 1, used for all 16 palettes).
 */
function bestAccentText(bg: string): string {
  return contrastRatio(bg, '#ffffff') >= contrastRatio(bg, '#000000') ? '#ffffff' : '#000000';
}

/**
 * The accent button is a gradient (accent → accent-2) with one text
 * color on top, so the text must clear 4.5:1 against BOTH ends. Pick
 * the better of white / black by its worse end; if it still fails an
 * end, step that end toward the opposite pole in 2% mixes — the least
 * change that makes the text pass. Returns the (possibly stepped) ends
 * plus the text color; deriveTheme uses the stepped ends as the theme's
 * accent tokens, so components never see a second, divergent pair.
 */
function gradientPair(
  accentIn: string,
  accent2In: string
): { accent: string; accent2: string; accentText: string } {
  let text = '#ffffff';
  let bestMin = -1;
  for (const candidate of ['#ffffff', '#000000']) {
    const min = Math.min(contrastRatio(candidate, accentIn), contrastRatio(candidate, accent2In));
    if (min > bestMin) {
      bestMin = min;
      text = candidate;
    }
  }
  let accent = accentIn;
  let accent2 = accent2In;
  if (bestMin >= 4.5) return { accent, accent2, accentText: text };
  const pole = text === '#ffffff' ? '#000000' : '#ffffff';
  for (let i = 1; i <= 50; i++) {
    const t = i * 0.02;
    if (contrastRatio(text, accent) < 4.5) accent = mixHex(accentIn, pole, t);
    if (contrastRatio(text, accent2) < 4.5) accent2 = mixHex(accent2In, pole, t);
    if (contrastRatio(text, accent) >= 4.5 && contrastRatio(text, accent2) >= 4.5) break;
  }
  return { accent, accent2, accentText: text };
}

/** Hex → rgba() string. */
function hexToRgba(hex: string, alpha: number): string {
  const [r, g, b] = hexToRgb(hex);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

/** Composite an rgba() color string over a solid hex background. */
function compositeOver(rgba: string, underHex: string): string {
  const m = /^rgba\((\d+), (\d+), (\d+), ([\d.]+)\)$/.exec(rgba);
  if (!m) return underHex;
  const a = Number(m[4]);
  const [ur, ug, ub] = hexToRgb(underHex);
  return rgbToHex(
    Number(m[1]) * a + ur * (1 - a),
    Number(m[2]) * a + ug * (1 - a),
    Number(m[3]) * a + ub * (1 - a),
  );
}

/** Euclidean distance between two colors in sRGB space (0–441). */
function rgbDistance(a: string, b: string): number {
  const [r1, g1, b1] = hexToRgb(a);
  const [r2, g2, b2] = hexToRgb(b);
  return Math.sqrt((r1 - r2) ** 2 + (g1 - g2) ** 2 + (b1 - b2) ** 2);
}

/**
 * The minimum sRGB distance the function color must keep from the
 * keyword color. Exact-hex inequality is not enough: in Mist the two
 * stepped colors landed a (−1, +2, 0) channel step apart — different
 * strings, the same perceived color, so keywords and function names
 * rendered indistinguishable anyway.
 */
const CODE_FN_MIN_DISTANCE = 24;

/**
 * The code-function color, guaranteed distinct from the code-keyword
 * color. Normally it is accent-2 stepped to 4.5:1 against the code
 * surface — but 'slate' palettes derive accent-2 from slot 3 in light
 * mode, the same source as the accent, so the two stepped colors can
 * come out the identical hex (or a hair's breadth from it). Then
 * derive from slot 4 instead; if even that stays too close, walk the
 * accent-2 hue around the wheel until the stepped result keeps a
 * visible distance from the keyword color.
 */
function codeFnColor(accent2: string, slot4: string, surface: string, codeKw: string): string {
  const farEnough = (c: string) => rgbDistance(c, codeKw) >= CODE_FN_MIN_DISTANCE;
  let fn = ensureContrast(accent2, surface, 4.5);
  if (farEnough(fn)) return fn;
  fn = ensureContrast(slot4, surface, 4.5);
  if (farEnough(fn)) return fn;
  const [h, s, l] = hexToHsl(accent2);
  for (let i = 1; i <= 12; i++) {
    fn = ensureContrast(hslToHex((h + i / 12) % 1, s, l), surface, 4.5);
    if (farEnough(fn)) return fn;
  }
  return fn;
}

// --- glass derivation ------------------------------------------------------
//
// Dark: translucent versions of the raised family (slots 1→2 mix), so the
// aurora accent glow bleeds through.
// Light: the pale slot tinted toward white (never raw white — the glass
// belongs to the palette), with a hairline border in slot-1 ink at 12%.
//
// Glassiness drives OPACITY as well as blur: at 0 the surfaces are fully
// opaque ("Solid" means solid), at 70 they sit at the classic Folio
// values, and at 100 they go a step more translucent ("Full frost").

/**
 * Glass surface alpha for a glassiness setting (0–100). Piecewise:
 * 0 → exactly 1.0, 70 → the classic per-mode value (0.62 dark / 0.55
 * light), 100 → 0.45 dark / 0.40 light. Interpolated between stops.
 */
export function glassAlpha(mode: 'dark' | 'light', glassiness: number): number {
  const g = Math.max(0, Math.min(100, glassiness));
  const classic = mode === 'dark' ? 0.62 : 0.55;
  const full = mode === 'dark' ? 0.45 : 0.4;
  if (g <= 70) return 1 - (1 - classic) * (g / 70);
  return classic - (classic - full) * ((g - 70) / 30);
}

/** Strong glass (menus, modals): 1.0 at glassiness 0, 0.84 at 70, 0.72 at 100. */
function glassStrongAlpha(glassiness: number): number {
  const g = Math.max(0, Math.min(100, glassiness));
  if (g <= 70) return 1 - (1 - 0.84) * (g / 70);
  return 0.84 - (0.84 - 0.72) * ((g - 70) / 30);
}

interface GlassTokens {
  /** Translucent glass surface (panels, cards). */
  glass: string;
  /** More opaque glass (menus, modals, dropdowns). */
  glassStrong: string;
  /** The glass fill as a solid hex — for surfaces that must not pay for
   *  backdrop-filter (note cards, chips) but should match the glass. */
  glassSolid: string;
  /** Hairline border for glass surfaces. */
  glassBorder: string;
  /** Inset specular highlight (top edge light). */
  glassHighlight: string;
  /** Aurora backdrop blob 1 (primary accent). */
  auroraA: string;
  /** Aurora backdrop blob 2 (secondary accent). */
  auroraB: string;
}

function deriveGlassTokens(palette: FolioPalette, mode: 'dark' | 'light', glassiness = 70): GlassTokens {
  const [s1, s2, s3, s4, s5, s6] = palette.slots;
  const accent2 = palette.slot6 === 'accent2' ? s6 : s3;
  const alpha = glassAlpha(mode, glassiness);
  const strongAlpha = glassStrongAlpha(glassiness);

  if (mode === 'dark') {
    const accent = s4;
    const fill = mixHex(s1, s2, 0.3);
    return {
      glass: hexToRgba(fill, alpha),
      glassStrong: hexToRgba(mixHex(s1, s2, 0.55), strongAlpha),
      glassSolid: fill,
      glassBorder: hexToRgba(s5, 0.16),
      glassHighlight: hexToRgba(s5, 0.1),
      auroraA: hexToRgba(accent, 0.16),
      auroraB: hexToRgba(accent2, 0.14),
    };
  }

  const accent = s3;
  const fill = mixHex(s5, '#ffffff', 0.55);
  return {
    glass: hexToRgba(fill, alpha),
    glassStrong: hexToRgba(fill, strongAlpha),
    glassSolid: fill,
    glassBorder: hexToRgba(s1, 0.12),
    glassHighlight: 'rgba(255, 255, 255, 0.75)',
    auroraA: hexToRgba(accent, 0.12),
    auroraB: hexToRgba(accent2, 0.1),
  };
}

/**
 * The effective background of a modal at FULL frost (glassiness 100):
 * the glass-strong fill at that setting (alpha 0.72) composited over
 * the modal scrim — a 50%-black layer over the app background. Text
 * tokens that appear inside modals (muted / faint / accent-as-text)
 * are stepped against this surface too: at full frost in light mode
 * the pale fill dragged toward the darkened backdrop lands mid-gray,
 * and tokens stepped only against the light surfaces sank to ~3.4:1
 * there (measured across the light palettes). Deriving against the
 * glassiness-100 surface covers every setting at or below it — the
 * lower the glassiness, the closer the real modal surface sits to the
 * opaque fill the tokens already clear.
 */
/** The full-frost modal composite over one scrimmed underlay color. */
function modalSurfaceOver(palette: FolioPalette, mode: 'dark' | 'light', underlay: string): string {
  const scrimmed = mixHex(underlay, '#000000', 0.5);
  const strong = deriveGlassTokens(palette, mode, 100).glassStrong;
  return compositeOver(strong, scrimmed);
}

export function modalEffectiveSurface(palette: FolioPalette, mode: 'dark' | 'light'): string {
  const [s1, , , , s5] = palette.slots;
  const bg = mode === 'dark' ? s1 : mixHex(s5, '#ffffff', 0.3);
  return modalSurfaceOver(palette, mode, bg);
}

/**
 * The same full-frost modal composite, but over a RAISED underlay: a
 * modal opened over a screen of raised cards (the note list, the
 * settings rows) sits on this slightly different surface, and it is
 * the worst case for some palettes — so the text tokens step against
 * it too.
 */
export function modalEffectiveSurfaceOverRaised(
  palette: FolioPalette,
  mode: 'dark' | 'light',
): string {
  const [s1, s2, , , s5] = palette.slots;
  const raised = mode === 'dark' ? mixHex(s1, s2, 0.5) : mixHex(s5, '#ffffff', 0.12);
  return modalSurfaceOver(palette, mode, raised);
}

/**
 * The glass-strong fill as a solid color — the surface a modal
 * actually presents at glassiness 0, where the strong alpha is
 * exactly 1 and nothing behind it shows through. Text inside a
 * "Solid"-setting modal sits on this fill, so the text tokens step
 * against it as well. (Compositing the glassiness-0 strong fill over
 * anything returns the fill itself, because its alpha is 1.)
 */
export function glassStrongFill(palette: FolioPalette, mode: 'dark' | 'light'): string {
  return compositeOver(deriveGlassTokens(palette, mode, 0).glassStrong, '#000000');
}

/** Map the glassiness setting (0–100) to backdrop-filter amounts.
 *  0 = almost solid (minimal blur), 100 = full frost. */
export function glassFilterForIntensity(glassiness: number): { blurPx: number; saturatePct: number } {
  const g = Math.max(0, Math.min(100, glassiness));
  return {
    blurPx: 6 + g * 0.18, // 6 – 24px
    saturatePct: 130 + g * 0.7, // 130% – 200%
  };
}

// --- derivation -------------------------------------------------------------

export interface ThemeTokens {
  bg: string;
  surface: string;
  raised: string;
  border: string;
  /** Strong border for controls that must read as tappable (the CSS
   *  .control-border / .control-card / .setting-row / .palette-bar
   *  recipes): the 25% text-over-bg mix, stepped until it clears
   *  ~3:1 against the worst of bg and raised — controls sit on raised
   *  rows and cards, not only on bg — solid. */
  borderStrong: string;
  text: string;
  muted: string;
  faint: string;
  accent: string;
  accent2: string;
  accentText: string;
  /** The accent stepped to clear 4.5:1 on every surface accent-
   *  colored TEXT sits on (bg, raised, solid glass, and the modal
   *  surfaces — see the textSurfaces set in deriveTheme), for links
   *  and labels. --accent itself stays the fill color. */
  accentTextColor: string;
  /** The accent stepped to clear 3:1 on every surface in the text
   *  surface set (bg, raised, solid glass, and the modal surfaces),
   *  for focus rings and selection indicators: a ring is a non-text
   *  indicator (WCAG 3:1), and the raw accent fill can sit under 3:1
   *  on its own background in some palettes. A selected control's
   *  ring shadow also lands on modal glass, not just on the app
   *  surfaces. */
  ring: string;
  danger: string;
  dangerText: string;
  ok: string;
  warn: string;
  shadow: string;
  /** Syntax-highlight colors for the markdown preview, all derived to
   *  clear 4.5:1 on the code-block background — the raised-85%-over-bg
   *  mix .md-preview pre paints (see index.css) — so code reads in
   *  every palette + mode. */
  codeKw: string;
  codeStr: string;
  codeNum: string;
  codeCom: string;
  codeFn: string;
  /** Selection background + text, guaranteed readable (see selectionPair). */
  selectionBg: string;
  selectionText: string;
  /** Glass material + aurora tints. */
  glass: string;
  glassStrong: string;
  glassSolid: string;
  glassBorder: string;
  glassHighlight: string;
  auroraA: string;
  auroraB: string;
}

/**
 * Selection colors, guaranteed readable by construction.
 *
 * Light mode is always a solid accent: the translucent wash rendered the
 * selected text in (nearly) the wash color in WebView2, so a selection was
 * unreadable there. Dark mode keeps the wash look — pre-mixed to a solid
 * hex over the background, so no color-mix ever reaches ::selection — but
 * only when the wash reads (contrast >= 4.5 against the text); otherwise
 * it falls back to the solid pair. A solid background that misses 4.5:1
 * is darkened in 5% steps until it passes, so every palette clears the
 * bar in both modes.
 */
function selectionPair(
  mode: 'dark' | 'light',
  bg: string,
  accent: string,
  text: string,
  accentText: string
): { selectionBg: string; selectionText: string } {
  if (mode === 'dark') {
    const washHex = mixHex(bg, accent, 0.45);
    if (contrastRatio(washHex, text) >= 4.5) {
      return { selectionBg: washHex, selectionText: text };
    }
  }
  let selectionBg = accent;
  let selectionText = accentText;
  for (let d = 0; d <= 1; d += 0.05) {
    selectionBg = mixHex(accent, '#000000', d);
    selectionText = bestAccentText(selectionBg);
    if (contrastRatio(selectionBg, selectionText) >= 4.5) break;
  }
  return { selectionBg, selectionText };
}

export function deriveTheme(palette: FolioPalette, mode: 'dark' | 'light', glassiness = 70): ThemeTokens {
  const [s1, s2, s3, s4, s5, s6] = palette.slots;
  const rawAccent2 = palette.slot6 === 'accent2' ? s6 : s3;
  const glassTokens = deriveGlassTokens(palette, mode, glassiness);

  if (mode === 'dark') {
    const bg = s1;
    const text = s5;
    const raised = mixHex(s1, s2, 0.5);
    // The gradient pair may step the accent ends a few percent so the
    // button text clears 4.5:1 on both (see gradientPair).
    const grad = gradientPair(s4, rawAccent2);
    const accent = grad.accent;
    const accent2 = grad.accent2;
    // The surfaces text actually sits on: bg, raised cards, solid
    // glass, and the modal surfaces — the full-frost glass-strong
    // over the scrim (over the app background, and over a raised
    // underlay) plus the opaque glass-strong fill a modal presents
    // at glassiness 0. Muted / faint / accent-as-text AND the status
    // colors all render on modal glass (dialog text, the Restore
    // button), so every text token steps against the WORST of the
    // whole set: stepped against bg alone, the status colors sank
    // under 4.5:1 on modal glass in about half the palettes.
    const textSurfaces = [
      bg,
      raised,
      glassTokens.glassSolid,
      modalEffectiveSurface(palette, mode),
      modalEffectiveSurfaceOverRaised(palette, mode),
      glassStrongFill(palette, mode),
    ];
    const danger = ensureContrastMulti('#f87171', textSurfaces, 4.5);
    const ok = ensureContrastMulti('#4ade80', textSurfaces, 4.5);
    const warn = ensureContrastMulti('#fbbf24', textSurfaces, 4.5);
    const faintSeed = mixHex(s5, s4, 0.55);
    const faint = ensureContrastMulti(faintSeed, textSurfaces, 4.5);
    // Syntax colors render ONLY inside code blocks, whose background
    // is the raised-85%-over-bg mix (see index.css .md-preview pre) —
    // all five derive against THAT surface. Deriving against plain bg
    // (the old code, with the comment color's mix inverted) left them
    // under 4.5:1 on the real surface in up to 21 of 32 combos.
    const preBg = mixHex(bg, raised, 0.85);
    const codeKw = ensureContrast(accent, preBg, 4.5);
    return {
      bg,
      surface: s1,
      raised,
      border: mixHex(s1, s5, 0.14),
      borderStrong: ensureContrastMulti(mixHex(bg, text, 0.25), [bg, raised], 3.0),
      text,
      muted: ensureContrastMulti(mixHex(s5, s4, 0.3), textSurfaces, 4.5),
      faint,
      accent,
      accent2,
      accentText: grad.accentText,
      accentTextColor: ensureContrastMulti(accent, textSurfaces, 4.5),
      ring: ensureContrastMulti(accent, textSurfaces, 3.0),
      danger,
      dangerText: bestAccentText(danger),
      ok,
      warn,
      shadow: hexToRgba(accent, 0.25),
      codeKw,
      codeStr: ensureContrast(ok, preBg, 4.5),
      codeNum: ensureContrast(warn, preBg, 4.5),
      codeCom: ensureContrast(faintSeed, preBg, 4.5),
      codeFn: codeFnColor(accent2, s4, preBg, codeKw),
      ...selectionPair(mode, bg, accent, text, grad.accentText),
      ...glassTokens,
    };
  }

  // Light: surface is the pale slot tinted toward white; ink is slot 1.
  const bg = mixHex(s5, '#ffffff', 0.3);
  const text = s1;
  const raised = mixHex(s5, '#ffffff', 0.12);
  const grad = gradientPair(s3, rawAccent2);
  const accent = grad.accent;
  const accent2 = grad.accent2;
  // Same worst-surface rule as dark mode (see above).
  const textSurfaces = [
    bg,
    raised,
    glassTokens.glassSolid,
    modalEffectiveSurface(palette, mode),
    modalEffectiveSurfaceOverRaised(palette, mode),
    glassStrongFill(palette, mode),
  ];
  const danger = ensureContrastMulti('#dc2626', textSurfaces, 4.5);
  const ok = ensureContrastMulti('#16a34a', textSurfaces, 4.5);
  const warn = ensureContrastMulti('#d97706', textSurfaces, 4.5);
  const faintSeed = mixHex(s1, bg, 0.42);
  const faint = ensureContrastMulti(faintSeed, textSurfaces, 4.5);
  // Same code-surface rule as dark mode: all five syntax colors
  // derive against the pre background mix, not plain bg.
  const preBg = mixHex(bg, raised, 0.85);
  const codeKw = ensureContrast(accent, preBg, 4.5);
  return {
    bg,
    surface: bg,
    raised,
    border: mixHex(s1, bg, 0.82),
    borderStrong: ensureContrastMulti(mixHex(bg, text, 0.25), [bg, raised], 3.0),
    text,
    muted: ensureContrastMulti(mixHex(s3, s1, 0.35), textSurfaces, 4.5),
    faint,
    accent,
    accent2,
    accentText: grad.accentText,
    accentTextColor: ensureContrastMulti(accent, textSurfaces, 4.5),
    ring: ensureContrastMulti(accent, textSurfaces, 3.0),
    danger,
    dangerText: bestAccentText(danger),
    ok,
    warn,
    shadow: hexToRgba(accent, 0.18),
    codeKw,
    codeStr: ensureContrast(ok, preBg, 4.5),
    codeNum: ensureContrast(warn, preBg, 4.5),
    codeCom: ensureContrast(faintSeed, preBg, 4.5),
    codeFn: codeFnColor(accent2, s4, preBg, codeKw),
    ...selectionPair(mode, bg, accent, text, grad.accentText),
    ...glassTokens,
  };
}

// Theme swaps FADE: the color tokens are registered with @property
// (see index.css), so changing them on <html> interpolates every
// consumer over 300 ms — but only while the .theme-fade class arms the
// transition. The fade is gated on the (palette, mode) pair ACTUALLY
// changing: a glassiness-only change (the slider drags applyTheme on
// every tick) must update the glass tokens instantly, not restart a
// 300 ms color fade thirty times a second. The very first apply of a
// session (startup) also stays instant — there is no old palette on
// screen to fade from.
let lastAppliedThemeKey: string | null = null;
let fadeTimer: ReturnType<typeof setTimeout> | undefined;

/** localStorage key for the pre-paint boot theme (see index.html). */
export const BOOT_THEME_KEY = 'folio_boot_theme';

/**
 * Apply a palette + mode: sets the design tokens as CSS variables on
 * <html> and toggles the .dark class. Call whenever settings change.
 */
export function applyTheme(paletteId: string, mode: 'dark' | 'light', glassiness = 70): void {
  const palette = paletteById(paletteId);
  const t = deriveTheme(palette, mode, glassiness);
  const root = document.documentElement;

  const themeKey = `${palette.id}|${mode}`;
  if (lastAppliedThemeKey !== null && lastAppliedThemeKey !== themeKey) {
    root.classList.add('theme-fade');
    if (fadeTimer !== undefined) clearTimeout(fadeTimer);
    fadeTimer = setTimeout(() => root.classList.remove('theme-fade'), 350);
    // Flush styles NOW, with the fade armed and the OLD token values still
    // in place. Without this, the class and the new values below land in
    // the same style recalc, the browser sees no before/after change, and
    // the tokens snap instead of transitioning (verified by probe: the
    // class-only path interpolates, the same-task path does not).
    void root.offsetWidth;
  }
  lastAppliedThemeKey = themeKey;

  root.setAttribute('data-palette', palette.id);
  if (mode === 'dark') root.classList.add('dark');
  else root.classList.remove('dark');
  // UA chrome that keys off color-scheme (form controls, scrollbars)
  // follows the app's mode instead of the OS.
  root.style.colorScheme = mode;

  const set = (name: string, value: string) => root.style.setProperty(name, value);
  set('--bg', t.bg);
  set('--surface', t.surface);
  set('--raised', t.raised);
  set('--border', t.border);
  set('--border-strong', t.borderStrong);
  set('--text', t.text);
  set('--muted', t.muted);
  set('--faint', t.faint);
  set('--accent', t.accent);
  set('--accent-2', t.accent2);
  set('--accent-text', t.accentText);
  set('--accent-text-color', t.accentTextColor);
  set('--ring', t.ring);
  set('--danger', t.danger);
  set('--danger-text', t.dangerText);
  set('--ok', t.ok);
  set('--warn', t.warn);
  set('--shadow', t.shadow);
  set('--code-kw', t.codeKw);
  set('--code-str', t.codeStr);
  set('--code-num', t.codeNum);
  set('--code-com', t.codeCom);
  set('--code-fn', t.codeFn);
  set('--selection-bg', t.selectionBg);
  set('--selection-text', t.selectionText);
  // Glass material.
  set('--glass', t.glass);
  set('--glass-strong', t.glassStrong);
  set('--glass-solid', t.glassSolid);
  set('--glass-border', t.glassBorder);
  set('--glass-highlight', t.glassHighlight);
  set('--aurora-a', t.auroraA);
  set('--aurora-b', t.auroraB);
  const filter = glassFilterForIntensity(glassiness);
  set('--blur', `${Math.round(filter.blurPx)}px`);
  set('--saturate', `${Math.round(filter.saturatePct)}%`);

  // Boot-theme mirror: index.html's pre-paint script reads these three
  // values and sets them as inline vars on <html> before first paint,
  // so the window never flashes the default Forest colors on the way
  // to the user's palette. Best-effort — a storage failure only costs
  // the flash, never the apply.
  try {
    localStorage.setItem(
      BOOT_THEME_KEY,
      JSON.stringify({ bg: t.bg, text: t.text, accent: t.accent }),
    );
  } catch {
    /* storage unavailable (private mode, quota) — skip the mirror */
  }
}
