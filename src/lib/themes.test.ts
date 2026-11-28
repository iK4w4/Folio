import { describe, it, expect } from 'vitest';
import {
  PALETTES,
  deriveTheme,
  contrastRatio,
  glassAlpha,
  modalEffectiveSurface,
  modalEffectiveSurfaceOverRaised,
  glassStrongFill,
} from './themes';

/** Euclidean distance between two hex colors in sRGB space. */
function rgbDistance(a: string, b: string): number {
  const parse = (h: string): [number, number, number] => {
    const v = h.replace('#', '');
    return [parseInt(v.slice(0, 2), 16), parseInt(v.slice(2, 4), 16), parseInt(v.slice(4, 6), 16)];
  };
  const [r1, g1, b1] = parse(a);
  const [r2, g2, b2] = parse(b);
  return Math.sqrt((r1 - r2) ** 2 + (g1 - g2) ** 2 + (b1 - b2) ** 2);
}

// The revamp's theming contract: every token that carries text must clear
// WCAG 4.5:1 against the background it sits on, in EVERY palette × mode.
// The old fixed-ratio derivation failed 136 of 416 such checks (measured);
// deriveTheme now steps colors to the target (ensureContrast /
// gradientPair), and this suite is the lock that keeps it true.

const MODES = ['dark', 'light'] as const;

/** sRGB channel-wise mix, mirroring themes.ts mixHex (not exported). */
function mix(a: string, b: string, t: number): string {
  const parse = (h: string): [number, number, number] => {
    const v = h.replace('#', '');
    return [
      parseInt(v.slice(0, 2), 16),
      parseInt(v.slice(2, 4), 16),
      parseInt(v.slice(4, 6), 16),
    ];
  };
  const [r1, g1, b1] = parse(a);
  const [r2, g2, b2] = parse(b);
  const c = (x: number, y: number) =>
    Math.round(x + (y - x) * t)
      .toString(16)
      .padStart(2, '0');
  return `#${c(r1, r2)}${c(g1, g2)}${c(b1, b2)}`;
}

describe('theme derivation contrast guarantees', () => {
  for (const palette of PALETTES) {
    for (const mode of MODES) {
      describe(`${palette.name} (${mode})`, () => {
        const t = deriveTheme(palette, mode);

        it('text, muted and faint clear 4.5:1 on bg', () => {
          expect(contrastRatio(t.text, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.muted, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.faint, t.bg)).toBeGreaterThanOrEqual(4.5);
        });

        it('accent button text clears 4.5:1 on BOTH gradient ends', () => {
          expect(contrastRatio(t.accentText, t.accent)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.accentText, t.accent2)).toBeGreaterThanOrEqual(4.5);
        });

        it('accent-as-text clears 4.5:1 on bg', () => {
          expect(contrastRatio(t.accentTextColor, t.bg)).toBeGreaterThanOrEqual(4.5);
        });

        it('danger, ok and warn clear 4.5:1 on bg and differ from each other', () => {
          expect(contrastRatio(t.danger, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.ok, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.warn, t.bg)).toBeGreaterThanOrEqual(4.5);
          // The old Amber Navy bug: danger aliased to slot 6 made danger
          // and warn the identical hex. They must never collide again.
          expect(t.danger.toLowerCase()).not.toBe(t.warn.toLowerCase());
          expect(t.danger.toLowerCase()).not.toBe(t.ok.toLowerCase());
        });

        it('danger, ok and warn clear 4.5:1 on the modal surfaces too', () => {
          // Status-colored TEXT renders inside dialogs (the Restore
          // button, dialog messages) — on glass-strong over the scrim,
          // not on bg. Stepped against bg alone, all three sank under
          // 4.5:1 on the modal composite in about half the combos
          // (worst ~3.4). Derivation now steps them against the whole
          // text-surface set — this is the lock.
          const surfaces = [
            t.raised,
            t.glassSolid,
            modalEffectiveSurface(palette, mode),
            modalEffectiveSurfaceOverRaised(palette, mode),
            glassStrongFill(palette, mode),
          ];
          for (const surface of surfaces) {
            expect(contrastRatio(t.danger, surface)).toBeGreaterThanOrEqual(4.5);
            expect(contrastRatio(t.ok, surface)).toBeGreaterThanOrEqual(4.5);
            expect(contrastRatio(t.warn, surface)).toBeGreaterThanOrEqual(4.5);
          }
        });

        it('danger button text clears 4.5:1 on danger', () => {
          expect(contrastRatio(t.dangerText, t.danger)).toBeGreaterThanOrEqual(4.5);
        });

        it('selection pair clears 4.5:1', () => {
          expect(contrastRatio(t.selectionBg, t.selectionText)).toBeGreaterThanOrEqual(4.5);
        });

        it('code colors clear 4.5:1 on bg', () => {
          expect(contrastRatio(t.codeKw, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeStr, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeNum, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeCom, t.bg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeFn, t.bg)).toBeGreaterThanOrEqual(4.5);
        });

        it('muted and faint clear 4.5:1 on raised and solid glass too', () => {
          // Revamp3: muted/faint text also sits on raised cards and
          // glass-solid surfaces, so derivation steps them against the
          // worst of {bg, raised, glassSolid} — this is the lock.
          for (const surface of [t.raised, t.glassSolid]) {
            expect(contrastRatio(t.muted, surface)).toBeGreaterThanOrEqual(4.5);
            expect(contrastRatio(t.faint, surface)).toBeGreaterThanOrEqual(4.5);
          }
        });

        it('all five code colors clear 4.5:1 on the pre background mix', () => {
          // .md-preview pre paints color-mix(in srgb, raised 85%, bg) —
          // that is mix(bg, raised, 0.85) in mixHex terms. ALL syntax
          // colors render only on that surface, so all five must read
          // on it. (The old test mixed the inverse — 85% bg — and only
          // checked the comment color, so the suite passed while the
          // real surface failed in up to 21 of 32 combos.)
          const preBg = mix(t.bg, t.raised, 0.85);
          expect(contrastRatio(t.codeKw, preBg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeStr, preBg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeNum, preBg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeCom, preBg)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.codeFn, preBg)).toBeGreaterThanOrEqual(4.5);
        });

        it('muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface', () => {
          // A modal at glassiness 100 sits on glass-strong (alpha 0.72)
          // over a 50%-black scrim: in light mode that composite is a
          // mid-gray the light-surface stepping never saw, and these
          // tokens sank to ~3.4:1 there. Derivation now steps them
          // against modalEffectiveSurface too — this is the lock.
          const modal = modalEffectiveSurface(palette, mode);
          expect(contrastRatio(t.muted, modal)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.faint, modal)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(t.accentTextColor, modal)).toBeGreaterThanOrEqual(4.5);
        });

        it('muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill', () => {
          // The enlarged surface set: a modal over a screen of raised
          // cards composites over a raised underlay, not bg; and at
          // glassiness 0 a modal's surface is the opaque glass-strong
          // fill itself. Both are in the derivation set now.
          const surfaces = [
            modalEffectiveSurfaceOverRaised(palette, mode),
            glassStrongFill(palette, mode),
          ];
          for (const surface of surfaces) {
            expect(contrastRatio(t.muted, surface)).toBeGreaterThanOrEqual(4.5);
            expect(contrastRatio(t.faint, surface)).toBeGreaterThanOrEqual(4.5);
            expect(contrastRatio(t.accentTextColor, surface)).toBeGreaterThanOrEqual(4.5);
          }
        });

        it('accent-as-text clears 4.5:1 on raised and solid glass too', () => {
          for (const surface of [t.raised, t.glassSolid]) {
            expect(contrastRatio(t.accentTextColor, surface)).toBeGreaterThanOrEqual(4.5);
          }
        });

        it('focus ring clears 3:1 on bg, raised and solid glass', () => {
          expect(contrastRatio(t.ring, t.bg)).toBeGreaterThanOrEqual(3.0);
          expect(contrastRatio(t.ring, t.raised)).toBeGreaterThanOrEqual(3.0);
          expect(contrastRatio(t.ring, t.glassSolid)).toBeGreaterThanOrEqual(3.0);
        });

        it('focus ring clears 3:1 on the modal surfaces too', () => {
          // A selected control inside a dialog draws its ring shadow
          // on the modal glass around it, which was not in the ring's
          // surface set — in light mode it fell to ~2.3–2.8 there.
          const surfaces = [
            modalEffectiveSurface(palette, mode),
            modalEffectiveSurfaceOverRaised(palette, mode),
            glassStrongFill(palette, mode),
          ];
          for (const surface of surfaces) {
            expect(contrastRatio(t.ring, surface)).toBeGreaterThanOrEqual(3.0);
          }
        });

        it('strong border clears ~3:1 on bg and raised', () => {
          expect(contrastRatio(t.borderStrong, t.bg)).toBeGreaterThanOrEqual(2.9);
          expect(contrastRatio(t.borderStrong, t.raised)).toBeGreaterThanOrEqual(2.9);
        });

        it('code keyword and function colors keep a visible distance', () => {
          // 'slate' palettes derive light-mode accent-2 from slot 3 —
          // the accent's own source — so the two stepped colors used
          // to come out the identical hex in all ten of them. And hex
          // inequality alone is not enough: in Mist they landed a
          // single channel step apart, the same perceived color. The
          // lock is a real sRGB distance, in every combo.
          expect(rgbDistance(t.codeKw, t.codeFn)).toBeGreaterThanOrEqual(24);
        });
      });
    }
  }
});

describe('glassAlpha', () => {
  it('is exactly 1.0 at glassiness 0 (Solid means solid)', () => {
    expect(glassAlpha('dark', 0)).toBe(1.0);
    expect(glassAlpha('light', 0)).toBe(1.0);
  });

  it('hits the classic Folio values at glassiness 70', () => {
    expect(glassAlpha('dark', 70)).toBeCloseTo(0.62, 10);
    expect(glassAlpha('light', 70)).toBeCloseTo(0.55, 10);
  });

  it('goes more translucent at glassiness 100 and clamps out-of-range input', () => {
    expect(glassAlpha('dark', 100)).toBeCloseTo(0.45, 10);
    expect(glassAlpha('light', 100)).toBeCloseTo(0.4, 10);
    expect(glassAlpha('dark', -20)).toBe(1.0);
    expect(glassAlpha('dark', 140)).toBeCloseTo(0.45, 10);
  });

  it('decreases monotonically with glassiness', () => {
    for (const mode of MODES) {
      let prev = Infinity;
      for (let g = 0; g <= 100; g += 5) {
        const a = glassAlpha(mode, g);
        expect(a).toBeLessThanOrEqual(prev);
        prev = a;
      }
    }
  });
});
