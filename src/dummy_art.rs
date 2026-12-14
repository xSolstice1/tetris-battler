//! The training dummy's portrait, painted in code: a burlap sack head with stitched X
//! eyes and a stitched grin, straw poking out, a target on its chest, a rope at the neck,
//! on a wooden post with arms, in a warm practice-room light.

use macroquad::prelude::{Color, Image};

fn rgb(c: u32) -> [f32; 3] {
    [((c >> 16) & 0xff) as f32 / 255.0, ((c >> 8) & 0xff) as f32 / 255.0, (c & 0xff) as f32 / 255.0]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn scale(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

/// Cheap hash noise in 0..1 for a cell.
fn noise(x: i32, y: i32, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263) ^ salt.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    (h ^ (h >> 16)) as f32 / u32::MAX as f32
}

/// Distance from p to the segment a-b.
fn seg(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

/// Burlap: a woven texture of over-and-under threads, shaded by `light`.
fn burlap(base: u32, px: i32, py: i32, cell: f32, light: f32) -> [f32; 3] {
    let c = rgb(base);
    let (wx, wy) = ((px as f32 / cell) as i32, (py as f32 / cell) as i32);
    let weave = if (wx + wy) % 2 == 0 { 1.06 } else { 0.92 };
    let fleck = 0.9 + 0.2 * noise(px, py, 7);
    scale(c, weave * fleck * light)
}

/// The portrait, `n` pixels square.
pub fn portrait(n: u16) -> Image {
    let mut img = Image::gen_image_color(n, n, Color::new(0.0, 0.0, 0.0, 1.0));
    let s = n as f32;
    let cell = (s / 64.0).max(1.0);
    // Stitch half-width, in portrait units (0..1).
    let line = 0.011;
    let ink = rgb(0x2b1d12);
    for py in 0..n as i32 {
        for px in 0..n as i32 {
            let (u, v) = ((px as f32 + 0.5) / s, (py as f32 + 0.5) / s);
            // Back wall: warm, with a pool of light behind the head.
            let glow = (1.0 - ((u - 0.5).powi(2) + (v - 0.35).powi(2)).sqrt() / 0.55).max(0.0);
            let mut c = mix(rgb(0x14100c), rgb(0x3b2c1e), glow * glow + 0.15 * (1.0 - v));

            // The post and its arms.
            if (0.455..0.545).contains(&u) && v > 0.55 {
                let grain = 0.85 + 0.15 * ((v * 90.0 + noise(px / 3, 0, 3) * 3.0).sin() * 0.5 + 0.5);
                c = scale(rgb(0x7a5230), grain * if u < 0.47 { 1.15 } else { 1.0 });
            }
            if (0.585..0.64).contains(&v) && (0.14..0.86).contains(&u) {
                let grain = 0.85 + 0.15 * ((u * 90.0).sin() * 0.5 + 0.5);
                c = scale(rgb(0x6b4628), grain * if v < 0.6 { 1.15 } else { 1.0 });
            }

            // The body: a stuffed sack, rounded at the shoulders, darker to the right.
            let body_hw = 0.21 - 0.06 * ((0.56 - v).max(0.0) / 0.06).min(1.0).powi(2);
            if v > 0.5 && (u - 0.5).abs() < body_hw {
                let light = 1.05 - 0.35 * ((u - 0.5) / 0.21 + 1.0) / 2.0;
                c = burlap(0xb89058, px, py, cell, light);
                // Seams down the sides.
                if ((u - 0.5).abs() - (body_hw - 0.025)).abs() < 0.005 && (py / (2 * cell as i32).max(1)) % 2 == 0 {
                    c = ink;
                }
                // The target on its chest.
                let d = ((u - 0.5).powi(2) + (v - 0.74).powi(2)).sqrt();
                if d < 0.125 {
                    let ring = if d < 0.04 { 0xd2453a } else if d < 0.075 { 0xefe3c8 } else if d < 0.11 { 0xd2453a } else { 0xefe3c8 };
                    c = scale(rgb(ring), 0.92 + 0.1 * noise(px, py, 11));
                    if (d - 0.125).abs() < 0.008 {
                        c = ink;
                    }
                }
            }

            // Rope round the neck.
            if (0.455..0.515).contains(&v) && (u - 0.5).abs() < 0.085 {
                let twist = ((u * 60.0 + v * 60.0).sin() * 0.5 + 0.5) * 0.35 + 0.75;
                c = scale(rgb(0x9a7a44), twist);
            }

            // Straw poking out of the top of the head.
            for (i, &(ax, ay, bx, by)) in [(0.44, 0.17, 0.38, 0.08), (0.5, 0.15, 0.5, 0.05), (0.55, 0.16, 0.62, 0.07), (0.47, 0.16, 0.43, 0.06), (0.53, 0.15, 0.57, 0.05)].iter().enumerate() {
                if seg((u, v), (ax, ay), (bx, by)) < 0.009 {
                    c = scale(rgb(0xe8c35a), 0.85 + 0.08 * i as f32);
                }
            }

            // The head: a sack ball, lit from the top left, tied off at the neck.
            let (hx, hy, r) = (0.5, 0.31, 0.175);
            let d = ((u - hx).powi(2) + ((v - hy) * 1.05).powi(2)).sqrt();
            if d < r {
                let light = 1.12 - 0.5 * (((u - hx) + (v - hy)) / r * 0.5 + 0.5).clamp(0.0, 1.0);
                c = burlap(0xd6b57a, px, py, cell, light);
                // Stitched X eyes.
                for ex in [0.435, 0.565] {
                    let (a, b) = ((ex - 0.03, 0.27), (ex + 0.03, 0.33));
                    let (a2, b2) = ((ex - 0.03, 0.33), (ex + 0.03, 0.27));
                    if seg((u, v), a, b) < line || seg((u, v), a2, b2) < line {
                        c = ink;
                    }
                }
                // A stitched grin: a curve and the stitches across it.
                let mouth_y = 0.37 + 2.2 * (u - 0.5).powi(2);
                if (u - 0.5).abs() < 0.075 && (v - mouth_y).abs() < line * 0.6 {
                    c = ink;
                }
                for sx in [-0.05, -0.017, 0.017, 0.05] {
                    let my = 0.37 + 2.2 * sx * sx;
                    if seg((u, v), (0.5 + sx, my - 0.016), (0.5 + sx, my + 0.016)) < line * 0.5 {
                        c = ink;
                    }
                }
                // A patch sewn on one cheek.
                if (0.58..0.64).contains(&u) && (0.36..0.41).contains(&v) {
                    c = burlap(0x9c7446, px, py, cell, light);
                }
            } else if d < r + 0.01 {
                c = ink;
            }
            // A soft vignette.
            let vig = 1.0 - 0.35 * (((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt() / 0.7).powi(2);
            let c = scale(c, vig);
            img.set_pixel(px as u32, py as u32, Color::new(c[0].min(1.0), c[1].min(1.0), c[2].min(1.0), 1.0));
        }
    }
    img
}

