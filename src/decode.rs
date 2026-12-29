//! Turns files into pixels, at no more detail than was asked for.
use fast_image_resize as fir;
use std::io::Cursor;

pub type Res<T> = Result<T, String>;

pub struct Rgb {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// A decoded picture, plus the size of the original it came from.
pub struct Decoded {
    pub img: Rgb,
    pub full: (u32, u32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Jpeg,
    Heic,
    Other,
}

pub fn kind(b: &[u8]) -> Kind {
    if b.starts_with(&[0xFF, 0xD8]) {
        Kind::Jpeg
    } else if b.get(4..8) == Some(b"ftyp") {
        Kind::Heic
    } else {
        Kind::Other
    }
}

pub const EXTENSIONS: [&str; 13] = ["jpg", "jpeg", "jpe", "jfif", "heic", "heif", "hif", "png", "webp", "gif", "bmp", "tif", "tiff"];
/// Pictures above this many pixels are refused, so a bad file cannot eat all memory.
const MAX_PIXELS: u64 = 400_000_000;

/// Decodes `b`, upright. The result's long side is at least `want` when the
/// original has that much, and may be larger. `None` means every pixel.
pub fn decode(b: &[u8], orientation: u32, want: Option<u32>) -> Res<Decoded> {
    let k = kind(b);
    let d = match k {
        Kind::Jpeg => jpeg(b, want)?,
        Kind::Heic => heic(b)?,
        Kind::Other => other(b)?,
    };
    // HEIC carries its own rotation, already applied by the decoder.
    if k == Kind::Heic || orientation <= 1 {
        return Ok(d);
    }
    let swap = orientation >= 5;
    Ok(Decoded { img: orient(d.img, orientation), full: if swap { (d.full.1, d.full.0) } else { d.full } })
}

fn whole(img: Rgb) -> Decoded {
    Decoded { full: (img.w, img.h), img }
}

fn jpeg(b: &[u8], want: Option<u32>) -> Res<Decoded> {
    if want.is_none() {
        let opt = zune_jpeg::zune_core::options::DecoderOptions::default().jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGB).set_max_width(65_535).set_max_height(65_535);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(Cursor::new(b), opt);
        if let Ok(px) = d.decode()
            && let Some((w, h)) = d.dimensions()
            && px.len() == w * h * 3
        {
            return Ok(whole(Rgb { w: w as u32, h: h as u32, px }));
        }
    }
    let mut d = jpeg_decoder::Decoder::new(b);
    d.read_info().map_err(|e| e.to_string())?;
    let full = d.info().ok_or("no header")?;
    let (fw, fh) = (u32::from(full.width), u32::from(full.height));
    if u64::from(fw) * u64::from(fh) > MAX_PIXELS {
        return Err("too large".into());
    }
    if let Some(want) = want {
        let k = (f64::from(want) / f64::from(fw.max(fh))).min(1.0);
        let s = |v: u32| (f64::from(v) * k).ceil() as u16;
        d.scale(s(fw), s(fh)).map_err(|e| e.to_string())?;
    }
    let px = d.decode().map_err(|e| e.to_string())?;
    let i = d.info().ok_or("no header")?;
    use jpeg_decoder::PixelFormat as P;
    let px = match i.pixel_format {
        P::RGB24 => px,
        P::L8 => px.iter().flat_map(|v| [*v; 3]).collect(),
        P::L16 => px.as_chunks::<2>().0.iter().flat_map(|v| [u16::from_ne_bytes([v[0], v[1]]) as f32 / 257.0; 3]).map(|v| v as u8).collect(),
        P::CMYK32 => px
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|c| {
                let k = 255 - u32::from(c[3]);
                [0, 1, 2].map(|i| ((255 - u32::from(c[i])) * k / 255) as u8)
            })
            .collect(),
    };
    Ok(Decoded { img: Rgb { w: i.width.into(), h: i.height.into(), px }, full: (fw, fh) })
}

fn heic(b: &[u8]) -> Res<Decoded> {
    let opt = heic_rs::DecodeOptions::default().with_layout(heic_rs::PixelLayout::Rgb8).with_max_pixels(Some(MAX_PIXELS)).with_threads(Some(1));
    let i = heic_rs::decode(b, &opt).map_err(|e| e.to_string())?;
    Ok(whole(Rgb { w: i.width, h: i.height, px: i.data }))
}

fn other(b: &[u8]) -> Res<Decoded> {
    let mut r = image::ImageReader::new(Cursor::new(b)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(MAX_PIXELS * 4);
    r.limits(lim);
    let i = r.decode().map_err(|e| e.to_string())?;
    let (w, h) = (i.width(), i.height());
    let px = if i.color().has_alpha() {
        // Transparent parts sit on dark grey, close to the wall behind them.
        i.into_rgba8()
            .pixels()
            .flat_map(|p| {
                let a = u32::from(p[3]);
                [0, 1, 2].map(|c| ((u32::from(p[c]) * a + 28 * (255 - a)) / 255) as u8)
            })
            .collect()
    } else {
        i.into_rgb8().into_raw()
    };
    Ok(whole(Rgb { w, h, px }))
}

pub fn orient(i: Rgb, o: u32) -> Rgb {
    let (w, h) = (i.w as usize, i.h as usize);
    let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut px = Vec::with_capacity(i.px.len());
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                8 => (w - 1 - y, x),
                _ => (x, y),
            };
            let p = (sy * w + sx) * 3;
            px.extend_from_slice(&i.px[p..p + 3]);
        }
    }
    Rgb { w: nw as u32, h: nh as u32, px }
}

pub fn resize(i: &Rgb, w: u32, h: u32) -> Res<Rgb> {
    let (w, h) = (w.max(1), h.max(1));
    let src = fir::images::ImageRef::new(i.w, i.h, &i.px, fir::PixelType::U8x3).map_err(|e| e.to_string())?;
    let mut dst = fir::images::Image::new(w, h, fir::PixelType::U8x3);
    let opt = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom));
    fir::Resizer::new().resize(&src, &mut dst, &opt).map_err(|e| e.to_string())?;
    Ok(Rgb { w, h, px: dst.into_vec() })
}

pub const TINY: u32 = 16;
pub const SMALL: u32 = 64;
pub const LARGE: u32 = 256;
pub const TINY_BYTES: usize = (TINY * TINY * 3) as usize;

/// The three thumbnails kept for each photo. All are squeezed to a square;
/// the shader stretches them back, so no texture space goes to waste.
pub struct Thumbs {
    pub tiny: Vec<u8>,
    pub small: Vec<u8>,
    pub large: Vec<u8>,
    pub full: (u32, u32),
}

pub fn thumbs(b: &[u8], orientation: u32) -> Res<Thumbs> {
    // Ask by the long side, with room for wide pictures' short side.
    let d = decode(b, orientation, Some(LARGE + LARGE / 2))?;
    let large = resize(&d.img, LARGE, LARGE)?;
    let small = resize(&large, SMALL, SMALL)?;
    let tiny = resize(&small, TINY, TINY)?;
    Ok(Thumbs { tiny: tiny.px, small: encode(&small, 82)?, large: encode(&large, 80)?, full: d.full })
}

pub fn tiny_only(b: &[u8], orientation: u32) -> Res<Vec<u8>> {
    let d = decode(b, orientation, Some(SMALL))?;
    Ok(resize(&d.img, TINY, TINY)?.px)
}

fn encode(i: &Rgb, q: u8) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, q).encode(&i.px, i.w as u16, i.h as u16, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

/// RGBA pixels with their mip levels, ready for the graphics card.
pub struct Mips {
    pub w: u32,
    pub h: u32,
    pub levels: Vec<Vec<u8>>,
}

pub fn mips(i: &Rgb, max_levels: u32) -> Mips {
    let mut cur: Vec<u8> = Vec::with_capacity(i.px.len() / 3 * 4);
    for p in i.px.as_chunks::<3>().0 {
        cur.extend_from_slice(&[p[0], p[1], p[2], 255]);
    }
    let (mut w, mut h) = (i.w as usize, i.h as usize);
    let count = (32 - i.w.max(i.h).leading_zeros()).min(max_levels);
    let mut levels = Vec::new();
    for l in 0..count {
        if l + 1 == count {
            levels.push(std::mem::take(&mut cur));
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            let (a, b) = (y * 2 * w * 4, (y * 2 + 1).min(h - 1) * w * 4);
            for x in 0..nw {
                let (l, r) = (x * 8, (x * 2 + 1).min(w - 1) * 4);
                for c in 0..4 {
                    let s = u32::from(cur[a + l + c]) + u32::from(cur[a + r + c]) + u32::from(cur[b + l + c]) + u32::from(cur[b + r + c]);
                    next.push(((s + 2) / 4) as u8);
                }
            }
        }
        levels.push(std::mem::replace(&mut cur, next));
        (w, h) = (nw, nh);
    }
    Mips { w: i.w, h: i.h, levels }
}

/// The colour people would call the photo: lightness, strength and hue in
/// OKLCH, with vivid pixels counting for more than dull ones.
pub fn main_colour(tiny: &[u8]) -> [f32; 3] {
    let (mut l_sum, mut a_sum, mut b_sum, mut w_sum, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in tiny.as_chunks::<3>().0 {
        let [l, a, b] = oklab(p);
        let w = (a * a + b * b).sqrt() + 1e-4;
        l_sum += l;
        n += 1.0;
        a_sum += a * w;
        b_sum += b * w;
        w_sum += w;
    }
    let (a, b): (f32, f32) = (a_sum / w_sum, b_sum / w_sum);
    [l_sum / n, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

fn oklab(p: &[u8]) -> [f32; 3] {
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (lin(p[0]), lin(p[1]), lin(p[2]));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s]
}

pub fn colour_name([l, c, h]: [f32; 3]) -> &'static str {
    if c < 0.03 {
        return if l < 0.3 {
            "black"
        } else if l > 0.82 {
            "white"
        } else {
            "grey"
        };
    }
    match h {
        h if h < 10.0 => "pink",
        h if h < 45.0 => "red",
        h if h < 80.0 => {
            if l < 0.5 {
                "brown"
            } else {
                "orange"
            }
        }
        h if h < 115.0 => "yellow",
        h if h < 170.0 => "green",
        h if h < 215.0 => "teal",
        h if h < 280.0 => "blue",
        h if h < 325.0 => "purple",
        _ => "pink",
    }
}
