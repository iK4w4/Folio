//! Shrinking a picture for a small, sharp copy: the app icon drawn at the
//! exact pixel size the title bar needs, instead of a 1024-pixel picture
//! squeezed down by the graphics card, which blurs and shimmers.

/// Shrink a BGRA picture (alpha premultiplied, rows packed) to `to_w` x
/// `to_h` by area averaging: every source pixel adds to each target pixel
/// in proportion to how much of it the target covers. This is the
/// highest-quality way to make a picture smaller. Enlarging is not its
/// job; a target larger than the source is answered at the source size.
pub fn shrink(pixels: &[u8], width: u32, height: u32, to_w: u32, to_h: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let (tw, th) = (
        to_w.clamp(1, width.max(1)) as usize,
        to_h.clamp(1, height.max(1)) as usize,
    );
    if w == 0 || h == 0 || pixels.len() < w * h * 4 {
        return Vec::new();
    }
    let sx = w as f64 / tw as f64;
    let sy = h as f64 / th as f64;
    // Per axis, the source spans and weights for each target index.
    let spans = |count: usize, scale: f64, limit: usize| -> Vec<Vec<(usize, f64)>> {
        (0..count)
            .map(|i| {
                let start = i as f64 * scale;
                let end = start + scale;
                let mut taps = Vec::new();
                let mut j = start.floor() as usize;
                while (j as f64) < end && j < limit {
                    let lo = (j as f64).max(start);
                    let hi = ((j + 1) as f64).min(end);
                    if hi > lo {
                        taps.push((j, (hi - lo) / scale));
                    }
                    j += 1;
                }
                taps
            })
            .collect()
    };
    let xs = spans(tw, sx, w);
    let ys = spans(th, sy, h);
    let mut out = vec![0u8; tw * th * 4];
    for (ty, row_taps) in ys.iter().enumerate() {
        for (tx, col_taps) in xs.iter().enumerate() {
            let mut acc = [0f64; 4];
            for &(y, wy) in row_taps {
                let row = y * w * 4;
                for &(x, wx) in col_taps {
                    let weight = wx * wy;
                    let at = row + x * 4;
                    for c in 0..4 {
                        acc[c] += f64::from(pixels[at + c]) * weight;
                    }
                }
            }
            let at = (ty * tw + tx) * 4;
            for c in 0..4 {
                out[at + c] = acc[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_colour_stays_the_same_colour() {
        let pixels: Vec<u8> = [10u8, 20, 30, 255].repeat(9 * 9);
        let small = shrink(&pixels, 9, 9, 4, 4);
        assert_eq!(small.len(), 4 * 4 * 4);
        assert!(small.chunks(4).all(|p| p == [10, 20, 30, 255]));
    }

    #[test]
    fn halving_averages_each_block() {
        // 2x2 -> 1x1: black, white, black, white averages to mid grey.
        let pixels = [
            0u8, 0, 0, 255, 255, 255, 255, 255, //
            0, 0, 0, 255, 255, 255, 255, 255,
        ];
        assert_eq!(shrink(&pixels, 2, 2, 1, 1), vec![128, 128, 128, 255]);
    }

    #[test]
    fn a_target_larger_than_the_source_is_not_enlarged() {
        let pixels: Vec<u8> = [1u8, 2, 3, 4].repeat(4);
        assert_eq!(shrink(&pixels, 2, 2, 8, 8).len(), 2 * 2 * 4);
    }

    #[test]
    fn short_input_gives_nothing() {
        assert!(shrink(&[0; 3], 2, 2, 1, 1).is_empty());
    }
}
