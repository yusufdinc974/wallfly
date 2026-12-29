//! Paints a fake photo library, so you can try Wallfly at any size without
//! needing (or publishing) real photos:
//!
//!     cargo run --release --example make_library -- ./demo 50000
//!
//! Optional third argument: the long side in pixels (default 900).
//! Dates, places and camera names in the files are invented.
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn r(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[(self.next() % v.len() as u64) as usize]
    }
}

type C = [f32; 3];
fn mix(a: C, b: C, t: f32) -> C {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn hex(h: u32) -> C {
    [(h >> 16 & 255) as f32, (h >> 8 & 255) as f32, (h & 255) as f32]
}
/// Fractal ridge line in 0..1, one value per column.
fn ridge(rng: &mut Rng, w: usize, rough: f32) -> Vec<f32> {
    let mut out = vec![0.0; w];
    let (mut amp, mut freq, mut total) = (1.0f32, rng.r(1.5, 3.5), 0.0);
    for _ in 0..7 {
        let pts: Vec<f32> = (0..freq as usize + 3).map(|_| rng.f()).collect();
        for (x, o) in out.iter_mut().enumerate() {
            let p = x as f32 / w as f32 * freq;
            let (i, t) = (p as usize, p.fract());
            let t = t * t * (3.0 - 2.0 * t);
            *o += amp * (pts[i] + (pts[i + 1] - pts[i]) * t);
        }
        total += amp;
        amp *= rough;
        freq *= 2.0;
    }
    out.iter_mut().for_each(|v| *v /= total);
    out
}

// sky top, sky low, far land, near land, sun
const SKIES: [[u32; 5]; 12] = [
    [0x1b2a4e, 0xf39a5b, 0x5b4a78, 0x16142a, 0xffe3a8],
    [0x3f7fc4, 0xcfe6f5, 0x7f9fb8, 0x27492f, 0xffffff],
    [0x0a1030, 0x2b3a78, 0x1d2750, 0x070a18, 0xe8ecff],
    [0xe86a5c, 0xffd08a, 0xa8506a, 0x3b1d3c, 0xfff4c8],
    [0x6fb7d8, 0xf6f0dc, 0xa9b98a, 0x4f7a34, 0xfffbe6],
    [0x8fa3b0, 0xe4e8ea, 0xb4c0c8, 0x5a6870, 0xffffff],
    [0x2d9aa8, 0xd8f3e4, 0x5fa58e, 0x145a4a, 0xfffbe0],
    [0x7a4fa0, 0xf7a8c4, 0x7a5590, 0x2c1a48, 0xffe8f0],
    [0xd9b27a, 0xf8e6c0, 0xd08a50, 0x8a4a28, 0xfffdf0],
    [0x1f6fe0, 0x9fd0ff, 0x4a80c0, 0xe8c890, 0xffffff],
    [0x243b2a, 0x9fbf7a, 0x3f6a3a, 0x16281a, 0xf4ffd0],
    [0xc23b4a, 0xff9d66, 0x7a2438, 0x2a0d18, 0xffe0b0],
];

fn paint(rng: &mut Rng, w: usize, h: usize) -> Vec<u8> {
    let pal = rng.pick(&SKIES).map(hex);
    let mut px = vec![[0.0f32; 3]; w * h];
    let s = w.max(h) as f32;
    let kind = rng.next() % 6;
    let horizon = rng.r(0.4, 0.68) * h as f32;
    let (sx, sy, sr) = (rng.r(0.15, 0.85) * w as f32, horizon * rng.r(0.25, 0.95), s * rng.r(0.02, 0.05));
    if kind == 4 {
        // Out-of-focus lights
        for y in 0..h {
            let c = mix(pal[3], pal[2], y as f32 / h as f32 * 0.7);
            px[y * w..(y + 1) * w].fill(c);
        }
        for _ in 0..rng.next() % 40 + 25 {
            let (cx, cy, r) = (rng.r(0.0, w as f32), rng.r(0.0, h as f32), s * rng.r(0.015, 0.08));
            let c = mix(pal[(rng.next() % 5) as usize], hex(0xffd9a0), rng.f() * 0.6);
            let a = rng.r(0.25, 0.75);
            for y in (cy - r).max(0.0) as usize..((cy + r) as usize + 1).min(h) {
                for x in (cx - r).max(0.0) as usize..((cx + r) as usize + 1).min(w) {
                    let d = (x as f32 - cx).hypot(y as f32 - cy) / r;
                    let k = ((1.0 - d) * 14.0).clamp(0.0, 1.0) * (0.75 + 0.25 * d.powi(6));
                    let p = &mut px[y * w + x];
                    *p = mix(*p, c, a * k);
                }
            }
        }
    } else {
        for y in 0..h {
            let t = (y as f32 / horizon).min(1.0);
            let row = mix(pal[0], pal[1], t * t * (3.0 - 2.0 * t));
            for x in 0..w {
                let d = (x as f32 - sx).hypot(y as f32 - sy);
                let glow = (sr / (d + sr)).powf(1.4) * 0.8;
                let disc = ((sr - d) / 1.5).clamp(0.0, 1.0);
                px[y * w + x] = mix(mix(row, pal[4], glow), pal[4], disc);
            }
        }
        if kind == 1 {
            // Sea with sun glitter
            let ripple = ridge(rng, h.max(8), 0.95);
            for y in horizon as usize..h {
                let depth = (y as f32 - horizon) / (h as f32 - horizon);
                let base = mix(pal[1], mix(pal[0], pal[3], 0.5), 0.35 + depth * 0.65);
                for x in 0..w {
                    let wave = ((x as f32 / s * 60.0 / (0.3 + depth) + ripple[y % ripple.len()] * 90.0).sin() + (y as f32 * 0.9).sin()) * 0.25 + 0.5;
                    let g = (-((x as f32 - sx) / (s * (0.04 + depth * 0.16))).powi(2)).exp();
                    px[y * w + x] = mix(base, pal[4], g * wave * 0.9 + wave * 0.06);
                }
            }
        }
        let layers = match kind {
            1 => 1,
            2 => 2,
            _ => 4,
        };
        for l in 0..layers {
            let t = l as f32 / layers.max(2) as f32 + 0.15;
            let c = mix(pal[2], pal[3], if kind == 1 { 0.2 } else { t });
            let r = ridge(rng, w, if kind == 3 { 0.35 } else { 0.55 });
            let top = horizon - h as f32 * (0.3 - t * 0.28);
            let amp = h as f32 * if kind == 1 { 0.12 } else { 0.3 };
            let bottom = if kind == 1 { horizon as usize } else { h };
            for x in 0..w {
                let y0 = if kind == 1 { horizon - (r[x] - 0.45).max(0.0) * amp * 2.0 } else { top - (r[x] - 0.5) * amp };
                for y in y0.max(0.0) as usize..bottom {
                    let shade = ((y as f32 - y0) / (h as f32 * 0.5)).min(1.0);
                    let mut k = mix(mix(c, pal[1], 0.18), c, shade * 2.0);
                    if kind == 5 && l < 3 && (y as f32) < y0 + h as f32 * 0.05 * r[x] {
                        k = mix(k, [245.0, 248.0, 252.0], 0.8); // snow
                    }
                    px[y * w + x] = k;
                }
            }
        }
        if kind == 2 {
            // Skyline with lit windows
            let mut x = 0usize;
            while x < w {
                let bw = (s * rng.r(0.03, 0.09)) as usize + 2;
                let y0 = (horizon + h as f32 * rng.r(-0.32, 0.12)).max(0.0) as usize;
                let c = mix(pal[3], pal[2], rng.f() * 0.4);
                let u = (s / 110.0).max(3.0) as usize;
                let seed = rng.next();
                for y in y0..h {
                    for xx in x..(x + bw).min(w) {
                        let (gx, gy) = ((xx - x) / u, (y - y0) / u);
                        let lit = Rng(seed ^ (gx * 7919 + gy * 104_729) as u64).f() < 0.3;
                        let win = gx % 2 == 1 && gy % 2 == 1 && lit;
                        px[y * w + xx] = if win { mix(c, hex(0xffdf9a), 0.85) } else { c };
                    }
                }
                x += bw;
            }
        }
    }
    let ex = rng.r(0.9, 1.1);
    let mut out = Vec::with_capacity(w * h * 3);
    let mut n = rng.next() | 1;
    for (i, p) in px.iter().enumerate() {
        n ^= n << 13;
        n ^= n >> 7;
        n ^= n << 17;
        let (u, v) = ((i % w) as f32 / w as f32 - 0.5, (i / w) as f32 / h as f32 - 0.5);
        let vig = 1.0 - (u * u + v * v) * 0.45;
        let grain = (n & 7) as f32 - 3.5;
        for c in p {
            out.push((c * ex * vig + grain).clamp(0.0, 255.0) as u8);
        }
    }
    out
}

const PLACES: [(&str, f64, f64, f32); 22] = [
    ("Istanbul", 41.0082, 28.9784, 9.0),
    ("Kas", 36.2018, 29.6377, 3.0),
    ("Goreme", 38.6431, 34.8289, 2.0),
    ("Berlin", 52.5200, 13.4050, 6.0),
    ("Munich", 48.1374, 11.5755, 2.0),
    ("Paris", 48.8566, 2.3522, 3.0),
    ("Lisbon", 38.7223, -9.1393, 3.0),
    ("Rome", 41.9028, 12.4964, 3.0),
    ("Amalfi", 40.6340, 14.6027, 1.0),
    ("Reykjavik", 64.1466, -21.9426, 2.0),
    ("Vik", 63.4186, -19.0060, 1.0),
    ("Oslo", 59.9139, 10.7522, 1.0),
    ("Tokyo", 35.6762, 139.6503, 4.0),
    ("Kyoto", 35.0116, 135.7681, 3.0),
    ("New York", 40.7128, -74.0060, 3.0),
    ("Moab", 38.5733, -109.5498, 1.0),
    ("Banff", 51.1784, -115.5708, 1.0),
    ("Marrakesh", 31.6295, -7.9811, 2.0),
    ("Cape Town", -33.9249, 18.4241, 1.0),
    ("Hanoi", 21.0278, 105.8342, 2.0),
    ("Athens", 37.9838, 23.7275, 2.0),
    ("Barcelona", 41.3874, 2.1686, 2.0),
];
const CAMERAS: [(&str, &str); 6] = [("Apple", "iPhone 15 Pro"), ("Apple", "iPhone 12"), ("Google", "Pixel 8"), ("SONY", "ILCE-7M4"), ("FUJIFILM", "X-T5"), ("samsung", "SM-S921B")];

fn exif(date: &str, gps: Option<(f64, f64)>, cam: (&str, &str), thumb: &[u8]) -> Vec<u8> {
    use exif::{Field, In, Rational, Tag, Value};
    let ascii = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
    let dms = |v: f64| {
        let v = v.abs();
        let m = v.fract() * 60.0;
        let r = |num: f64, denom: u32| Rational { num: (num * denom as f64) as u32, denom };
        Value::Rational(vec![r(v.trunc(), 1), r(m.trunc(), 1), r(m.fract() * 60.0, 1000)])
    };
    let mut f = vec![(Tag::DateTimeOriginal, ascii(date)), (Tag::Make, ascii(cam.0)), (Tag::Model, ascii(cam.1))];
    if let Some((la, lo)) = gps {
        f.push((Tag::GPSLatitudeRef, ascii(if la < 0.0 { "S" } else { "N" })));
        f.push((Tag::GPSLatitude, dms(la)));
        f.push((Tag::GPSLongitudeRef, ascii(if lo < 0.0 { "W" } else { "E" })));
        f.push((Tag::GPSLongitude, dms(lo)));
    }
    let f: Vec<Field> = f.into_iter().map(|(tag, value)| Field { tag, ifd_num: In::PRIMARY, value }).collect();
    let mut w = exif::experimental::Writer::new();
    f.iter().for_each(|x| w.push_field(x));
    w.set_jpeg(thumb, In::THUMBNAIL);
    let mut buf = std::io::Cursor::new(b"Exif\0\0".to_vec());
    let mut body = std::io::Cursor::new(Vec::new());
    w.write(&mut body, false).expect("exif");
    buf.get_mut().extend(body.into_inner());
    buf.into_inner()
}

fn jpeg(rgb: &[u8], w: usize, h: usize, q: u8, app1: Option<&[u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut out, q);
    if let Some(a) = app1 {
        e.add_app_segment(1, a.to_vec()).expect("app1");
    }
    e.encode(rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).expect("jpeg");
    out
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(a.get(1).map_or("demo", |s| s));
    let n: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);
    let long: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(900);
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    one(dir, i, long);
                }
            });
        }
    });
    println!("{n} pictures in {}", dir.display());
}

fn one(dir: &Path, i: usize, long: usize) {
    let mut rng = Rng(i as u64 * 7_777_777 + 42);
    let year = 2015 + (rng.f().powf(0.7) * 11.99) as i32;
    // Pictures come in trips: a place and a month shared by many.
    let mut trip = Rng(((year as u64) << 8) | (rng.next() % 14));
    let month = trip.next() % 12 + 1;
    let total: f32 = PLACES.iter().map(|p| p.3).sum();
    let mut k = trip.r(0.0, total);
    let place = PLACES
        .iter()
        .find(|p| {
            k -= p.3;
            k <= 0.0
        })
        .unwrap_or(&PLACES[0]);
    let cam = *rng.pick(&CAMERAS);
    let (day, hh, mm, ss) = (rng.next() % 28 + 1, rng.next() % 15 + 7, rng.next() % 60, rng.next() % 60);
    let date = format!("{year}:{month:02}:{day:02} {hh:02}:{mm:02}:{ss:02}");
    let short = long * if rng.f() < 0.5 { 2 } else { 3 } / if rng.f() < 0.5 { 3 } else { 4 };
    let (w, h) = if rng.f() < 0.3 { (short, long) } else { (long, short) };
    let rgb = paint(&mut rng, w, h);
    let (tw, th) = (160, (160 * h / w).max(1));
    let small: Vec<u8> = (0..th).flat_map(|y| (0..tw).map(move |x| (y * h / th * w + x * w / tw) * 3)).flat_map(|o| rgb[o..o + 3].to_vec()).collect();
    let gps = (rng.f() < 0.85).then(|| (place.1 + rng.r(-0.02, 0.02) as f64, place.2 + rng.r(-0.02, 0.02) as f64));
    let app1 = exif(&date, gps, cam, &jpeg(&small, tw, th, 70, None));
    let folder = dir.join(format!("{year}")).join(format!("{month:02} {}", place.0));
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join(format!("IMG_{i:06}.jpg")), jpeg(&rgb, w, h, 86, Some(&app1))).expect("write");
}
