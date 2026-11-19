//! The three tray icons, drawn in code as 32×32 RGBA (Windows scales them to the tray size).
//!
//! All three share a graphite dial with a light rim, which reads on light and dark taskbars alike:
//! - idle: a light tick at 12 o'clock and a centre dot;
//! - clicker running: a lit accent centre (the indicator lamp of the UI);
//! - timer armed: an accent three-quarter ring (a countdown) around a centre dot.

use std::sync::OnceLock;

use tauri::image::Image;

/// Edge length of the generated icons in pixels.
pub const SIZE: u32 = 32;

/// Which state the tray icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayIconKind {
    /// Nothing running.
    Idle,
    /// The clicker is active.
    Clicker,
    /// A task (power or process timer) is armed or paused.
    Timer,
}

type Rgb = [u8; 3];

/// Light rim and marks (`--ink` of the dark theme).
const LIGHT: Rgb = [0xEC, 0xE8, 0xDF];
/// Dial face (`--surface` of the dark theme).
const GRAPHITE: Rgb = [0x1A, 0x1A, 0x18];
/// Signal orange (`--accent` of the dark theme).
const ACCENT: Rgb = [0xFF, 0x6A, 0x2B];

/// Subsamples per axis for anti-aliasing.
const SUBSAMPLES: u32 = 4;

/// The icon for `kind`, rendered once and cached.
pub fn image(kind: TrayIconKind) -> Image<'static> {
    static ICONS: OnceLock<[Vec<u8>; 3]> = OnceLock::new();
    let icons = ICONS.get_or_init(|| {
        [
            render(TrayIconKind::Idle),
            render(TrayIconKind::Clicker),
            render(TrayIconKind::Timer),
        ]
    });
    let rgba = match kind {
        TrayIconKind::Idle => &icons[0],
        TrayIconKind::Clicker => &icons[1],
        TrayIconKind::Timer => &icons[2],
    };
    Image::new(rgba, SIZE, SIZE)
}

/// A shape in icon coordinates (pixel centres at `x + 0.5`).
enum Shape {
    Disc {
        r: f32,
    },
    /// Ring sector between `inner` and `outer` radius, clockwise from `start` (degrees, 0 = 12 o'clock)
    /// over `sweep` degrees.
    Arc {
        inner: f32,
        outer: f32,
        start: f32,
        sweep: f32,
    },
    /// Segment from `a` to `b` with round caps of radius `r`.
    Capsule {
        a: (f32, f32),
        b: (f32, f32),
        r: f32,
    },
}

const CENTRE: f32 = SIZE as f32 / 2.0;

impl Shape {
    fn contains(&self, x: f32, y: f32) -> bool {
        let (dx, dy) = (x - CENTRE, y - CENTRE);
        match *self {
            Self::Disc { r } => dx * dx + dy * dy <= r * r,
            Self::Arc {
                inner,
                outer,
                start,
                sweep,
            } => {
                let d2 = dx * dx + dy * dy;
                if d2 < inner * inner || d2 > outer * outer {
                    return false;
                }
                // Clockwise angle from 12 o'clock (screen y grows downwards).
                let angle = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
                (angle - start).rem_euclid(360.0) <= sweep
            }
            Self::Capsule { a, b, r } => {
                let (abx, aby) = (b.0 - a.0, b.1 - a.1);
                let (apx, apy) = (x - a.0, y - a.1);
                let len2 = abx * abx + aby * aby;
                let t = if len2 > 0.0 {
                    ((apx * abx + apy * aby) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (cx, cy) = (a.0 + t * abx - x, a.1 + t * aby - y);
                cx * cx + cy * cy <= r * r
            }
        }
    }
}

/// The layers of an icon, bottom first.
fn layers(kind: TrayIconKind) -> Vec<(Shape, Rgb)> {
    let mut layers = vec![
        (Shape::Disc { r: 15.0 }, LIGHT),
        (Shape::Disc { r: 13.0 }, GRAPHITE),
    ];
    match kind {
        TrayIconKind::Idle => {
            layers.push((
                Shape::Capsule {
                    a: (CENTRE, 6.5),
                    b: (CENTRE, 9.5),
                    r: 1.4,
                },
                LIGHT,
            ));
            layers.push((Shape::Disc { r: 2.6 }, LIGHT));
        }
        TrayIconKind::Clicker => {
            layers.push((Shape::Disc { r: 7.5 }, ACCENT));
        }
        TrayIconKind::Timer => {
            layers.push((
                Shape::Arc {
                    inner: 6.5,
                    outer: 10.0,
                    start: 0.0,
                    sweep: 270.0,
                },
                ACCENT,
            ));
            layers.push((Shape::Disc { r: 2.4 }, LIGHT));
        }
    }
    layers
}

/// Rasterises `kind` into straight (non-premultiplied) RGBA with 4×4 supersampling.
fn render(kind: TrayIconKind) -> Vec<u8> {
    let layers = layers(kind);
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let step = 1.0 / SUBSAMPLES as f32;
    let samples = (SUBSAMPLES * SUBSAMPLES) as f32;
    for py in 0..SIZE {
        for px in 0..SIZE {
            // Premultiplied accumulation, composited bottom-up with "over".
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for (shape, colour) in &layers {
                let mut hits = 0u32;
                for sy in 0..SUBSAMPLES {
                    for sx in 0..SUBSAMPLES {
                        let x = px as f32 + (sx as f32 + 0.5) * step;
                        let y = py as f32 + (sy as f32 + 0.5) * step;
                        if shape.contains(x, y) {
                            hits += 1;
                        }
                    }
                }
                let coverage = hits as f32 / samples;
                if coverage > 0.0 {
                    let keep = 1.0 - coverage;
                    r = f32::from(colour[0]) / 255.0 * coverage + r * keep;
                    g = f32::from(colour[1]) / 255.0 * coverage + g * keep;
                    b = f32::from(colour[2]) / 255.0 * coverage + b * keep;
                    a = coverage + a * keep;
                }
            }
            let i = ((py * SIZE + px) * 4) as usize;
            if a > 0.0 {
                rgba[i] = to_byte(r / a);
                rgba[i + 1] = to_byte(g / a);
                rgba[i + 2] = to_byte(b / a);
                rgba[i + 3] = to_byte(a);
            }
        }
    }
    rgba
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * SIZE + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn icons_have_the_expected_size_and_differ() {
        let idle = render(TrayIconKind::Idle);
        let clicker = render(TrayIconKind::Clicker);
        let timer = render(TrayIconKind::Timer);
        for icon in [&idle, &clicker, &timer] {
            assert_eq!(icon.len(), (SIZE * SIZE * 4) as usize);
            // Corners are transparent, the dial is opaque.
            assert_eq!(pixel(icon, 0, 0)[3], 0);
            assert_eq!(pixel(icon, 16, 24)[3], 255);
        }
        assert_ne!(idle, clicker);
        assert_ne!(idle, timer);
        assert_ne!(clicker, timer);
    }

    #[test]
    fn marks_use_the_right_colours() {
        let clicker = render(TrayIconKind::Clicker);
        assert_eq!(
            pixel(&clicker, 16, 16),
            [ACCENT[0], ACCENT[1], ACCENT[2], 255]
        );
        let timer = render(TrayIconKind::Timer);
        // The ring is lit at 3 o'clock (90°) and dark at 10:30 (315°), past the 270° sweep.
        assert_eq!(
            pixel(&timer, 24, 16),
            [ACCENT[0], ACCENT[1], ACCENT[2], 255]
        );
        assert_eq!(
            pixel(&timer, 10, 10),
            [GRAPHITE[0], GRAPHITE[1], GRAPHITE[2], 255]
        );
        let idle = render(TrayIconKind::Idle);
        assert_eq!(pixel(&idle, 16, 16), [LIGHT[0], LIGHT[1], LIGHT[2], 255]);
    }
}
