//! Draws the picture of the sign-in screen: `cargo xtask art` writes
//! `crates/client-gui/assets/welcome.png`.
//!
//! A tower of glass server blades with blinking lights stands on a perspective grid, a network of
//! glowing nodes around it, and two small instrument cards (a graph and bars) float beside it.
//! Everything is computed, nothing is a photo or a copy of someone's artwork.
use crate::icon::{circle, fill, glow, linear, rgba, rounded, solid};
use anyhow::{Context, Result};
use tiny_skia::{FillRule, LineCap, LineJoin, PathBuilder, Pixmap, Stroke, Transform};

const W: u32 = 1200;
const H: u32 = 1500;

/// A small repeatable random generator, so the picture is the same every time.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32) / (u32::MAX >> 1) as f32
    }
}

fn line(canvas: &mut Pixmap, a: (f32, f32), b: (f32, f32), width: f32, color: tiny_skia::Color) {
    let mut p = PathBuilder::new();
    p.move_to(a.0, a.1);
    p.line_to(b.0, b.1);
    if let Some(path) = p.finish() {
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        canvas.stroke_path(&path, &solid(color), &stroke, Transform::identity(), None);
    }
}

fn outline(canvas: &mut Pixmap, path: &tiny_skia::Path, width: f32, color: tiny_skia::Color) {
    let stroke = Stroke {
        width,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    canvas.stroke_path(path, &solid(color), &stroke, Transform::identity(), None);
}

/// A glass panel: a pale gradient, a bright top edge and a thin outline.
fn glass(canvas: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, strength: f32) {
    let body = rounded(x, y, w, h, r);
    fill(
        canvas,
        &body,
        &linear(
            (x, y),
            (x + w * 0.4, y + h),
            vec![
                (0.0, rgba(255, 255, 255, 0.20 * strength)),
                (1.0, rgba(180, 200, 255, 0.05 * strength)),
            ],
        ),
    );
    outline(canvas, &body, 1.6, rgba(210, 225, 255, 0.34 * strength));
    // The light edge along the top.
    line(
        canvas,
        (x + r, y + 1.5),
        (x + w - r, y + 1.5),
        2.0,
        rgba(255, 255, 255, 0.5 * strength),
    );
}

pub fn draw() -> Result<()> {
    let mut canvas = Pixmap::new(W, H).context("a canvas")?;
    let (w, h) = (W as f32, H as f32);
    let whole = rounded(0.0, 0.0, w, h, 0.0);

    // Night sky: deep blue at the top, violet in the middle, teal at the foot.
    fill(
        &mut canvas,
        &whole,
        &linear(
            (0.0, 0.0),
            (w * 0.3, h),
            vec![
                (0.0, rgba(7, 10, 32, 1.0)),
                (0.45, rgba(28, 20, 92, 1.0)),
                (1.0, rgba(8, 40, 92, 1.0)),
            ],
        ),
    );
    // Big lights.
    fill(
        &mut canvas,
        &whole,
        &glow(860.0, 260.0, 760.0, rgba(99, 102, 241, 0.62)),
    );
    fill(
        &mut canvas,
        &whole,
        &glow(120.0, 1280.0, 820.0, rgba(6, 182, 212, 0.42)),
    );
    fill(
        &mut canvas,
        &whole,
        &glow(620.0, 760.0, 640.0, rgba(168, 85, 247, 0.20)),
    );

    // Dust and stars.
    let mut rng = Rng(7);
    for _ in 0..220 {
        let (x, y) = (rng.next() * w, rng.next() * h * 0.75);
        let r = 0.8 + rng.next() * 2.0;
        fill(
            &mut canvas,
            &circle(x, y, r),
            &solid(rgba(200, 215, 255, 0.15 + rng.next() * 0.6)),
        );
    }

    // The floor: a grid that runs to a point on the horizon.
    let (horizon, vx) = (930.0_f32, 600.0_f32);
    for i in 0..16 {
        // Rows crowd together towards the horizon.
        let t = (i as f32 / 15.0).powf(2.1);
        let y = horizon + t * (h - horizon);
        let a = 0.05 + 0.28 * t;
        line(&mut canvas, (0.0, y), (w, y), 1.4, rgba(90, 210, 255, a));
    }
    for i in -14..=14 {
        let x = vx + i as f32 * 150.0;
        line(
            &mut canvas,
            (vx + i as f32 * 14.0, horizon),
            (x, h),
            1.4,
            rgba(90, 210, 255, 0.20),
        );
    }
    // The grid fades into the haze at the horizon.
    fill(
        &mut canvas,
        &rounded(0.0, horizon - 60.0, w, 180.0, 0.0),
        &linear(
            (0.0, horizon - 60.0),
            (0.0, horizon + 120.0),
            vec![
                (0.0, rgba(28, 20, 92, 0.0)),
                (0.45, rgba(40, 30, 120, 0.85)),
                (1.0, rgba(28, 20, 92, 0.0)),
            ],
        ),
    );

    // The network: nodes joined to each other and to the tower.
    let centre = (600.0_f32, 700.0_f32);
    let nodes = [
        (160.0, 560.0, 11.0),
        (250.0, 880.0, 9.0),
        (120.0, 1100.0, 8.0),
        (330.0, 380.0, 8.0),
        (470.0, 210.0, 10.0),
        (760.0, 150.0, 8.0),
        (1010.0, 420.0, 11.0),
        (1070.0, 760.0, 9.0),
        (960.0, 1010.0, 10.0),
        (860.0, 1230.0, 8.0),
        (420.0, 1180.0, 9.0),
        (700.0, 1340.0, 7.0),
    ];
    for (i, n) in nodes.iter().enumerate() {
        line(
            &mut canvas,
            (n.0, n.1),
            centre,
            1.6,
            rgba(120, 190, 255, 0.22),
        );
        let next = nodes[(i + 1) % nodes.len()];
        line(
            &mut canvas,
            (n.0, n.1),
            (next.0, next.1),
            1.2,
            rgba(150, 140, 255, 0.20),
        );
    }
    for (i, n) in nodes.iter().enumerate() {
        let c = if i % 3 == 0 {
            (34, 211, 238)
        } else if i % 3 == 1 {
            (129, 140, 248)
        } else {
            (192, 132, 252)
        };
        fill(
            &mut canvas,
            &circle(n.0, n.1, n.2 * 4.0),
            &glow(n.0, n.1, n.2 * 4.0, rgba(c.0, c.1, c.2, 0.55)),
        );
        fill(
            &mut canvas,
            &circle(n.0, n.1, n.2),
            &solid(rgba(c.0, c.1, c.2, 1.0)),
        );
        fill(
            &mut canvas,
            &circle(n.0 - n.2 * 0.3, n.1 - n.2 * 0.3, n.2 * 0.35),
            &solid(rgba(255, 255, 255, 0.8)),
        );
    }

    // Shadow and glow under the tower.
    fill(
        &mut canvas,
        &whole,
        &glow(600.0, 1010.0, 430.0, rgba(34, 211, 238, 0.30)),
    );
    for i in 0..10 {
        let k = i as f32;
        fill(
            &mut canvas,
            &rounded(
                150.0 + k * 10.0,
                985.0 + k * 2.5,
                900.0 - k * 20.0,
                50.0 - k * 3.0,
                25.0,
            ),
            &solid(rgba(4, 6, 24, 0.07)),
        );
    }

    // The tower: six glass blades, each slightly shifted, with lights and vents.
    let blades = 6;
    for i in 0..blades {
        let k = i as f32;
        let (bw, bh) = (620.0, 112.0);
        let x = 290.0 + if i % 2 == 0 { -14.0 } else { 18.0 };
        let y = 480.0 + k * (bh + 18.0) - 4.0 * k;
        // The blade's own shadow on the one below.
        fill(
            &mut canvas,
            &rounded(x + 8.0, y + bh - 6.0, bw - 16.0, 30.0, 12.0),
            &solid(rgba(4, 6, 24, 0.22)),
        );
        fill(
            &mut canvas,
            &rounded(x, y, bw, bh, 22.0),
            &linear(
                (x, y),
                (x, y + bh),
                vec![
                    (0.0, rgba(34, 36, 110, 0.97)),
                    (1.0, rgba(20, 24, 84, 0.97)),
                ],
            ),
        );
        glass(&mut canvas, x, y, bw, bh, 22.0, 1.0);
        // Vents.
        for v in 0..9 {
            let vx = x + 40.0 + v as f32 * 20.0;
            line(
                &mut canvas,
                (vx, y + 34.0),
                (vx, y + bh - 34.0),
                3.0,
                rgba(255, 255, 255, 0.16),
            );
        }
        // Lights: some on, in the colours of the application.
        let palette = [
            (52, 211, 153),
            (34, 211, 238),
            (129, 140, 248),
            (251, 191, 36),
        ];
        for l in 0..4 {
            let lx = x + bw - 150.0 + l as f32 * 30.0;
            let on = ((i * 7 + l * 3) % 5) != 0;
            let c = palette[(i + l) % palette.len()];
            if on {
                fill(
                    &mut canvas,
                    &circle(lx, y + 40.0, 22.0),
                    &glow(lx, y + 40.0, 22.0, rgba(c.0, c.1, c.2, 0.65)),
                );
                fill(
                    &mut canvas,
                    &circle(lx, y + 40.0, 6.5),
                    &solid(rgba(c.0, c.1, c.2, 1.0)),
                );
            } else {
                fill(
                    &mut canvas,
                    &circle(lx, y + 40.0, 6.0),
                    &solid(rgba(255, 255, 255, 0.18)),
                );
            }
        }
        // A slider, the mark of the program, on the right of every second blade.
        let (sx, sy) = (x + bw - 160.0, y + bh - 36.0);
        line(
            &mut canvas,
            (sx, sy),
            (sx + 120.0, sy),
            4.0,
            rgba(255, 255, 255, 0.28),
        );
        let knob = sx + 120.0 * (0.2 + 0.15 * ((i * 3) % 5) as f32);
        fill(
            &mut canvas,
            &circle(knob, sy, 9.0),
            &solid(rgba(255, 255, 255, 0.95)),
        );
    }

    // A floating card with a graph, top right.
    glass(&mut canvas, 770.0, 260.0, 340.0, 190.0, 24.0, 1.1);
    let pts = [0.2, 0.35, 0.28, 0.55, 0.42, 0.7, 0.6, 0.85, 0.72];
    let mut path = PathBuilder::new();
    let mut area = PathBuilder::new();
    for (i, p) in pts.iter().enumerate() {
        let (px, py) = (800.0 + i as f32 * 33.0, 425.0 - p * 130.0);
        if i == 0 {
            path.move_to(px, py);
            area.move_to(px, 425.0);
            area.line_to(px, py);
        } else {
            path.line_to(px, py);
            area.line_to(px, py);
        }
    }
    area.line_to(800.0 + 8.0 * 33.0, 425.0);
    area.close();
    if let Some(a) = area.finish() {
        fill(
            &mut canvas,
            &a,
            &linear(
                (0.0, 290.0),
                (0.0, 425.0),
                vec![
                    (0.0, rgba(34, 211, 238, 0.45)),
                    (1.0, rgba(34, 211, 238, 0.0)),
                ],
            ),
        );
    }
    if let Some(p) = path.finish() {
        let stroke = Stroke {
            width: 4.0,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        canvas.stroke_path(
            &p,
            &solid(rgba(103, 232, 249, 1.0)),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    fill(
        &mut canvas,
        &circle(800.0 + 8.0 * 33.0, 425.0 - 0.72 * 130.0, 7.0),
        &solid(rgba(255, 255, 255, 1.0)),
    );
    line(
        &mut canvas,
        (800.0, 296.0),
        (880.0, 296.0),
        6.0,
        rgba(255, 255, 255, 0.5),
    );

    // A second card with bars, left.
    glass(&mut canvas, 36.0, 700.0, 230.0, 160.0, 22.0, 1.0);
    for (i, v) in [0.45, 0.7, 0.35, 0.85, 0.6, 0.95].iter().enumerate() {
        let x = 58.0 + i as f32 * 33.0;
        let top = 835.0 - v * 100.0;
        let bar = rounded(x, top, 22.0, 835.0 - top, 7.0);
        fill(
            &mut canvas,
            &bar,
            &linear(
                (0.0, top),
                (0.0, 835.0),
                vec![
                    (0.0, rgba(192, 132, 252, 1.0)),
                    (1.0, rgba(99, 102, 241, 0.7)),
                ],
            ),
        );
    }

    // A round gauge, bottom right.
    glass(&mut canvas, 940.0, 1140.0, 210.0, 210.0, 34.0, 1.0);
    let (gx, gy, gr) = (1045.0_f32, 1245.0_f32, 62.0_f32);
    let arc = |from: f32, to: f32| {
        let mut p = PathBuilder::new();
        let steps = 48;
        for s in 0..=steps {
            let a = from + (to - from) * s as f32 / steps as f32;
            let (x, y) = (gx + gr * a.cos(), gy + gr * a.sin());
            if s == 0 {
                p.move_to(x, y);
            } else {
                p.line_to(x, y);
            }
        }
        p.finish()
    };
    let start = std::f32::consts::PI * 0.75;
    let full = std::f32::consts::PI * 1.5;
    let thick = Stroke {
        width: 16.0,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    if let Some(p) = arc(start, start + full) {
        canvas.stroke_path(
            &p,
            &solid(rgba(255, 255, 255, 0.14)),
            &thick,
            Transform::identity(),
            None,
        );
    }
    if let Some(p) = arc(start, start + full * 0.86) {
        canvas.stroke_path(
            &p,
            &solid(rgba(52, 211, 153, 1.0)),
            &thick,
            Transform::identity(),
            None,
        );
    }
    line(
        &mut canvas,
        (gx - 22.0, gy + 4.0),
        (gx + 22.0, gy + 4.0),
        8.0,
        rgba(255, 255, 255, 0.85),
    );

    // A vignette keeps the eye in the middle.
    let mut edge = glow(w / 2.0, h / 2.0, 980.0, rgba(0, 0, 0, 0.0));
    let _ = &mut edge;
    for i in 0..14 {
        let k = i as f32;
        let inset = k * 9.0;
        let frame = {
            let mut p = PathBuilder::new();
            p.push_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, w, h).context("a frame")?);
            p.push_rect(
                tiny_skia::Rect::from_xywh(
                    inset * 3.0,
                    inset * 3.0,
                    w - inset * 6.0,
                    h - inset * 6.0,
                )
                .context("an inner frame")?,
            );
            p.finish().context("a frame path")?
        };
        canvas.fill_path(
            &frame,
            &solid(rgba(3, 4, 18, 0.035)),
            FillRule::EvenOdd,
            Transform::identity(),
            None,
        );
    }

    let out = std::path::Path::new("crates/client-gui/assets/welcome.png");
    std::fs::create_dir_all(out.parent().context("a folder")?)?;
    canvas.save_png(out).context("writing the picture")?;
    println!("Wrote {}", out.display());
    Ok(())
}
