//! Readable chip colors from an event's color: a soft tint of it behind a
//! deep shade of it, for light and for dark backgrounds. A bright color
//! (yellow, light green) under white text cannot be read; this can.

// h, s, l, r, g, b: the usual names in color math.
#![allow(clippy::many_single_char_names)]

use serde::Serialize;

/// Colors to draw an event title on, `#rrggbb` each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChipColors {
    pub bg: String,
    pub fg: String,
    pub bg_night: String,
    pub fg_night: String,
}

/// `None` when `hex` is not `#rrggbb`.
pub fn chip(hex: &str) -> Option<ChipColors> {
    let (h, s, _) = hsl(rgb(hex)?);
    let at = |sat: f64, light: f64| to_hex(from_hsl(h, s.min(sat), light));
    Some(ChipColors {
        bg: at(0.55, 0.88),
        fg: at(0.6, 0.2),
        bg_night: at(0.35, 0.22),
        fg_night: at(0.6, 0.9),
    })
}

fn rgb(hex: &str) -> Option<[f64; 3]> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    let c = |i: usize| {
        u8::from_str_radix(digits.get(i..i + 2)?, 16)
            .ok()
            .map(|v| f64::from(v) / 255.0)
    };
    Some([c(0)?, c(2)?, c(4)?])
}

fn to_hex([r, g, b]: [f64; 3]) -> String {
    // In 0..=255 after the clamp, so the cast keeps the value.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", c(r), c(g), c(b))
}

/// Hue (0..1), saturation, lightness.
fn hsl([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = f64::midpoint(max, min);
    let d = max - min;
    if d.abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if (max - r).abs() < f64::EPSILON {
        ((g - b) / d).rem_euclid(6.0)
    } else if (max - g).abs() < f64::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> [f64; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h * 6.0;
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp {
        v if v < 1.0 => (c, x, 0.0),
        v if v < 2.0 => (x, c, 0.0),
        v if v < 3.0 => (0.0, c, x),
        v if v < 4.0 => (0.0, x, c),
        v if v < 5.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn luminance(hex: &str) -> f64 {
        let lin = |v: f64| {
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let [r, g, b] = rgb(hex).unwrap();
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn titles_can_be_read_on_every_color() {
        // The app's palette, Google's event colors (banana, sage…), grey.
        for hex in [
            "#d93f3f", "#e8833a", "#e6b422", "#3a9c5b", "#2b8a9e", "#4a5fd9", "#8e5bd0", "#7a7a7a",
            "#4a90d9", "#f6bf26", "#33b679", "#7986cb", "#e67c73", "#039be5", "#ffffff", "#000000",
        ] {
            let c = chip(hex).unwrap();
            assert!(contrast(&c.bg, &c.fg) >= 7.0, "{hex} day {c:?}");
            assert!(
                contrast(&c.bg_night, &c.fg_night) >= 7.0,
                "{hex} night {c:?}"
            );
        }
    }

    #[test]
    fn keeps_the_hue() {
        let c = chip("#e6b422").unwrap();
        let (h, _, _) = hsl(rgb(&c.bg).unwrap());
        let (h0, _, _) = hsl(rgb("#e6b422").unwrap());
        assert!((h - h0).abs() < 0.01);
        assert_eq!(chip("red"), None);
        assert_eq!(rgb("#000000"), Some([0.0, 0.0, 0.0]));
        assert_eq!(to_hex(from_hsl(0.0, 0.0, 1.0)), "#ffffff");
    }
}
