//! Draws the application icon: `cargo xtask icon` writes `packaging/macos/icon/icon-1024.png`.
//!
//! A deep blue-to-violet rounded square with three tuning sliders in white glass: the three
//! knobs sit at different heights, which says "tuned" at a glance and still reads at 16 px.
use anyhow::{Context, Result};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap, Point,
    RadialGradient, SpreadMode, Stroke, Transform,
};

const SIZE: u32 = 1024;
/// The body of a macOS icon: 824 px of the 1024 canvas, corner radius 185.
const BODY: f32 = 824.0;
const MARGIN: f32 = (SIZE as f32 - BODY) / 2.0;
const RADIUS: f32 = 185.0;

pub(crate) fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba8(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

pub(crate) fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    let r = r.min(w / 2.0).min(h / 2.0);
    // The curve constant of a quarter circle.
    let k = r * 0.552_284_8;
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish().expect("a rounded rectangle")
}

pub(crate) fn circle(cx: f32, cy: f32, r: f32) -> Path {
    PathBuilder::from_circle(cx, cy, r).expect("a circle")
}

pub(crate) fn fill(pixmap: &mut Pixmap, path: &Path, paint: &Paint) {
    pixmap.fill_path(path, paint, FillRule::Winding, Transform::identity(), None);
}

pub(crate) fn solid(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    paint
}

pub(crate) fn linear(from: (f32, f32), to: (f32, f32), stops: Vec<(f32, Color)>) -> Paint<'static> {
    let shader = LinearGradient::new(
        Point::from_xy(from.0, from.1),
        Point::from_xy(to.0, to.1),
        stops
            .into_iter()
            .map(|(at, color)| GradientStop::new(at, color))
            .collect(),
        SpreadMode::Pad,
        Transform::identity(),
    )
    .expect("a gradient");
    Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    }
}

pub(crate) fn glow(cx: f32, cy: f32, r: f32, color: Color) -> Paint<'static> {
    let mut clear = color;
    clear.set_alpha(0.0);
    let shader = RadialGradient::new(
        Point::from_xy(cx, cy),
        0.0,
        Point::from_xy(cx, cy),
        r,
        vec![GradientStop::new(0.0, color), GradientStop::new(1.0, clear)],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .expect("a radial gradient");
    Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    }
}

pub fn draw() -> Result<()> {
    let mut canvas = Pixmap::new(SIZE, SIZE).context("a canvas")?;
    let s = SIZE as f32;
    let body = rounded(MARGIN, MARGIN, BODY, BODY, RADIUS);

    // A soft shadow under the body, as every macOS icon has.
    for i in 0..18 {
        let spread = i as f32 * 2.2;
        let shadow = rounded(
            MARGIN - spread + 4.0,
            MARGIN - spread + 22.0,
            BODY + spread * 2.0 - 8.0,
            BODY + spread * 2.0 - 8.0,
            RADIUS + spread,
        );
        fill(
            &mut canvas,
            &shadow,
            &solid(rgba(8, 12, 40, 0.008 + 0.001 * (18 - i) as f32)),
        );
    }

    // The body: deep indigo at the bottom left, electric blue to cyan at the top right.
    fill(
        &mut canvas,
        &body,
        &linear(
            (MARGIN, s - MARGIN),
            (s - MARGIN, MARGIN),
            vec![
                (0.0, rgba(24, 24, 92, 1.0)),
                (0.45, rgba(52, 76, 220, 1.0)),
                (1.0, rgba(34, 190, 240, 1.0)),
            ],
        ),
    );
    // Light from the top left, and a violet bloom at the bottom.
    fill(
        &mut canvas,
        &body,
        &glow(300.0, 250.0, 640.0, rgba(190, 220, 255, 0.20)),
    );
    fill(
        &mut canvas,
        &body,
        &glow(700.0, 940.0, 520.0, rgba(150, 90, 255, 0.30)),
    );

    // Three tracks and knobs.
    let tracks = [(342.0, 0.30), (512.0, 0.68), (682.0, 0.46)];
    let (top, bottom) = (292.0, 732.0);
    for (x, level) in tracks {
        let track = rounded(x - 22.0, top, 44.0, bottom - top, 22.0);
        fill(&mut canvas, &track, &solid(rgba(255, 255, 255, 0.22)));
        // The part of the track below the knob is lit.
        let y = top + (bottom - top) * level;
        let lit = rounded(x - 22.0, y, 44.0, bottom - y, 22.0);
        fill(
            &mut canvas,
            &lit,
            &linear(
                (x, y),
                (x, bottom),
                vec![
                    (0.0, rgba(255, 255, 255, 0.95)),
                    (1.0, rgba(190, 235, 255, 0.75)),
                ],
            ),
        );
        // The knob: a shadow, a white disc with a faint blue edge, a highlight.
        for i in 0..10 {
            fill(
                &mut canvas,
                &circle(x, y + 16.0, 64.0 + i as f32 * 2.5),
                &solid(rgba(10, 20, 80, 0.018)),
            );
        }
        fill(
            &mut canvas,
            &circle(x, y, 64.0),
            &solid(rgba(255, 255, 255, 1.0)),
        );
        fill(
            &mut canvas,
            &circle(x, y, 64.0),
            &linear(
                (x, y - 64.0),
                (x, y + 64.0),
                vec![
                    (0.0, rgba(255, 255, 255, 0.0)),
                    (1.0, rgba(120, 150, 240, 0.45)),
                ],
            ),
        );
        fill(
            &mut canvas,
            &circle(x, y, 26.0),
            &solid(rgba(60, 100, 240, 0.9)),
        );
    }

    // A thin bright edge on the body.
    let edge = rounded(
        MARGIN + 1.5,
        MARGIN + 1.5,
        BODY - 3.0,
        BODY - 3.0,
        RADIUS - 1.5,
    );
    let stroke = Stroke {
        width: 3.0,
        ..Stroke::default()
    };
    let paint = linear(
        (MARGIN, MARGIN),
        (MARGIN, s - MARGIN),
        vec![
            (0.0, rgba(255, 255, 255, 0.55)),
            (1.0, rgba(255, 255, 255, 0.08)),
        ],
    );
    canvas.stroke_path(&edge, &paint, &stroke, Transform::identity(), None);

    let out = std::path::Path::new("packaging/macos/icon/icon-1024.png");
    canvas.save_png(out).context("writing the icon")?;
    println!("wrote {}", out.display());
    Ok(())
}
