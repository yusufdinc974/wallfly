//! Files in, facts and pixels out.
use wallfly::{dates, decode, meta, places};

fn halves(w: u32, h: u32) -> decode::Rgb {
    // Left half red, right half blue, with a green top-left corner.
    let px = (0..h)
        .flat_map(|y| {
            (0..w).flat_map(move |x| {
                if x < w / 4 && y < h / 4 {
                    [0, 200, 0]
                } else if x < w / 2 {
                    [220, 0, 0]
                } else {
                    [0, 0, 220]
                }
            })
        })
        .collect();
    decode::Rgb { w, h, px }
}

fn jpeg(i: &decode::Rgb, app1: Option<Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = jpeg_encoder::Encoder::new(&mut out, 95);
    if let Some(a) = app1 {
        e.add_app_segment(1, a).unwrap();
    }
    e.encode(&i.px, i.w as u16, i.h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
    out
}

fn exif(fields: Vec<(exif::Tag, exif::Value)>) -> Vec<u8> {
    let f: Vec<_> = fields.into_iter().map(|(tag, value)| exif::Field { tag, ifd_num: exif::In::PRIMARY, value }).collect();
    let mut w = exif::experimental::Writer::new();
    f.iter().for_each(|f| w.push_field(f));
    let mut b = std::io::Cursor::new(Vec::new());
    w.write(&mut b, false).unwrap();
    [b"Exif\0\0".to_vec(), b.into_inner()].concat()
}

fn text(s: &str) -> exif::Value {
    exif::Value::Ascii(vec![s.as_bytes().to_vec()])
}

fn at(i: &decode::Rgb, x: u32, y: u32) -> [u8; 3] {
    let p = ((y * i.w + x) * 3) as usize;
    [i.px[p], i.px[p + 1], i.px[p + 2]]
}

fn is(c: [u8; 3], what: &str) -> bool {
    let [r, g, b] = c.map(i32::from);
    match what {
        "red" => r > g + 80 && r > b + 80,
        "green" => g > r + 80 && g > b + 80,
        _ => b > r + 80 && b > g + 80,
    }
}

#[test]
fn exif_is_understood() {
    use exif::{Rational as R, Tag, Value};
    let r = |a: [u32; 3]| Value::Rational(a.map(|n| R { num: n, denom: 1 }).to_vec());
    let b = jpeg(
        &halves(64, 48),
        Some(exif(vec![
            (Tag::DateTimeOriginal, text("2023:05:14 18:03:22")),
            (Tag::Make, text("SONY")),
            (Tag::Model, text("ILCE-7M4")),
            (Tag::GPSLatitudeRef, text("S")),
            (Tag::GPSLatitude, r([33, 55, 30])),
            (Tag::GPSLongitudeRef, text("E")),
            (Tag::GPSLongitude, r([18, 25, 0])),
            (Tag::Orientation, Value::Short(vec![6])),
        ])),
    );
    let m = meta::read(&b);
    assert_eq!(m.taken.map(dates::pretty).as_deref(), Some("14 May 2023, 18:03"));
    assert_eq!(m.camera, "Sony ILCE-7M4");
    assert_eq!(m.orientation, 6);
    let (la, lo) = m.gps.unwrap();
    assert!((la + 33.925).abs() < 0.001 && (lo - 18.4167).abs() < 0.001, "{la} {lo}");
}

#[test]
fn a_photo_without_facts_is_fine() {
    let m = meta::read(&jpeg(&halves(32, 32), None));
    assert_eq!((m.taken, m.gps, m.orientation), (None, None, 1));
    assert_eq!(meta::read(b"not a photo at all").orientation, 1);
}

#[test]
fn empty_dates_and_locations_are_ignored() {
    assert_eq!(dates::parse_exif("0000:00:00 00:00:00"), None);
    assert_eq!(dates::parse_exif("    :  :     :  :  "), None);
    assert_eq!(dates::parse_exif("2023:02:30 10:00:00"), None);
    assert!(dates::parse_exif("2024:02:29 10:00:00").is_some());
}

#[test]
fn dates_in_file_names() {
    let d = |s| dates::from_filename(s).map(dates::pretty);
    assert_eq!(d("IMG_20230514_180322.jpg").as_deref(), Some("14 May 2023, 18:03"));
    assert_eq!(d("PXL_20230514_180322123.jpg").as_deref(), Some("14 May 2023, 18:03"));
    assert_eq!(d("IMG-20230514-WA0001.jpg").as_deref(), Some("14 May 2023, 00:00"));
    assert_eq!(d("2023-05-14 18.03.22.png").as_deref(), Some("14 May 2023, 18:03"));
    assert_eq!(d("Screenshot 2023-05-14 at 18.03.22.png").as_deref(), Some("14 May 2023, 00:00"));
    assert_eq!(d("20230514180322.jpg").as_deref(), Some("14 May 2023, 18:03"));
    for no in ["DSC_0001.jpg", "IMG_1234567890.jpg", "2023.jpg", "20231399.jpg", "photo.jpg", "", "ünï-2023-é.jpg"] {
        assert_eq!(d(no), None, "{no}");
    }
}

#[test]
fn the_calendar_agrees_with_itself() {
    for day in (-60_000..40_000).step_by(7) {
        let (y, m, d) = dates::civil(day * 86_400);
        assert_eq!(dates::days_from_civil(y, m.into(), d.into()), day);
    }
}

#[test]
fn every_orientation_comes_out_upright() {
    // Where the green corner must land for each EXIF orientation.
    let corner = [(0, 0), (1, 0), (1, 1), (0, 1), (0, 0), (1, 0), (1, 1), (0, 1)];
    for o in 1..=8u32 {
        let d = decode::decode(&jpeg(&halves(80, 40), None), o, None).unwrap();
        let want = if o >= 5 { (40, 80) } else { (80, 40) };
        assert_eq!((d.img.w, d.img.h), want, "orientation {o}");
        assert_eq!(d.full, want);
        let (cx, cy) = corner[o as usize - 1];
        let p = at(&d.img, if cx == 0 { 3 } else { want.0 - 4 }, if cy == 0 { 3 } else { want.1 - 4 });
        assert!(is(p, "green"), "orientation {o}: {p:?}");
    }
}

#[test]
fn small_requests_decode_small_but_remember_the_real_size() {
    let b = jpeg(&halves(3200, 1600), None);
    let d = decode::decode(&b, 1, Some(300)).unwrap();
    assert!(d.img.w >= 300 && d.img.w <= 800, "{}", d.img.w);
    assert_eq!(d.full, (3200, 1600));
    let t = decode::thumbs(&b, 6).unwrap();
    assert_eq!(t.full, (1600, 3200));
    assert_eq!(t.tiny.len(), decode::TINY_BYTES);
}

#[test]
fn heic_from_a_phone_opens() {
    let i = halves(128, 96);
    let img = heic_rs::Image { width: 128, height: 96, layout: heic_rs::PixelLayout::Rgb8, data: i.px.clone() };
    let b = heic_rs::encode(&img, &heic_rs::EncodeOptions::lossless()).unwrap();
    assert_eq!(decode::kind(&b), decode::Kind::Heic);
    let d = decode::decode(&b, 1, None).unwrap();
    assert_eq!((d.img.w, d.img.h), (128, 96));
    assert!(is(at(&d.img, 4, 4), "green") && is(at(&d.img, 40, 80), "red") && is(at(&d.img, 120, 50), "blue"));
}

#[test]
fn other_formats_open() {
    let i = halves(60, 40);
    let buf = image::RgbImage::from_raw(60, 40, i.px.clone()).unwrap();
    for f in [image::ImageFormat::Png, image::ImageFormat::WebP, image::ImageFormat::Tiff, image::ImageFormat::Bmp, image::ImageFormat::Gif] {
        let mut b = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(buf.clone()).write_to(&mut b, f).unwrap();
        let d = decode::decode(b.get_ref(), 1, None).unwrap_or_else(|e| panic!("{f:?}: {e}"));
        assert!(is(at(&d.img, 50, 20), "blue"), "{f:?}");
    }
}

#[test]
fn broken_files_are_errors_not_crashes() {
    let good = jpeg(&halves(200, 100), None);
    let heic = heic_rs::encode(&heic_rs::Image { width: 64, height: 64, layout: heic_rs::PixelLayout::Rgb8, data: halves(64, 64).px }, &heic_rs::EncodeOptions::lossless()).unwrap();
    for file in [&good, &heic] {
        for cut in [0, 1, 2, 10, 50, file.len() / 2] {
            let _ = decode::decode(&file[..cut], 1, None);
            let _ = decode::thumbs(&file[..cut], 1);
            let _ = meta::read(&file[..cut]);
        }
        for i in (0..file.len()).step_by(17) {
            let mut b = file.clone();
            b[i] ^= 0xFF;
            // A decoder may give up by panicking; the app catches that.
            let _ = std::panic::catch_unwind(|| decode::thumbs(&b, 1).is_ok());
        }
    }
    assert!(decode::decode(b"", 1, None).is_err());
}

#[test]
fn colours_get_the_names_people_use() {
    let name = |rgb: [u8; 3]| decode::colour_name(decode::main_colour(&rgb.repeat(256)));
    for (rgb, want) in [
        ([220, 30, 30], "red"),
        ([240, 140, 20], "orange"),
        ([240, 220, 40], "yellow"),
        ([40, 160, 50], "green"),
        ([30, 90, 220], "blue"),
        ([130, 50, 180], "purple"),
        ([250, 130, 180], "pink"),
        ([110, 65, 25], "brown"),
        ([10, 10, 10], "black"),
        ([250, 250, 250], "white"),
        ([128, 128, 128], "grey"),
    ] {
        assert_eq!(name(rgb), want, "{rgb:?}");
    }
}

#[test]
fn mips_halve_down_to_one_pixel() {
    let m = decode::mips(&halves(100, 30), 16);
    assert_eq!(m.levels.len(), 7);
    let mut size = (100usize, 30usize);
    for l in &m.levels {
        assert_eq!(l.len(), size.0 * size.1 * 4);
        size = ((size.0 / 2).max(1), (size.1 / 2).max(1));
    }
}

#[test]
fn places_have_names() {
    let p = places::places();
    let at = |la, lo| p.find(la, lo).unwrap();
    assert_eq!(at(41.0082, 28.9784).city, "Istanbul");
    assert_eq!(at(40.9900, 29.0300).city, "Istanbul", "Kadikoy, across the water");
    assert_eq!(at(38.5733, -109.5498), places::Place { city: "Moab".into(), region: "Utah".into(), country: "United States".into() });
    assert_eq!(at(41.0082, 28.9784).country, "Türkiye");
    assert_eq!(at(41.9028, 12.4964).country, "Italy");
    assert_eq!(at(41.9022, 12.4539).country, "Vatican City");
    assert_eq!(at(-33.9249, 18.4241).country, "South Africa");
    assert_eq!(at(64.1466, -21.9426).city, "Reykjavík");
    // Either side of the date line.
    assert_eq!(at(-16.5, 179.99).country, "Fiji");
    assert_eq!(at(-16.5, -179.99).country, "Fiji");
    // Mid-ocean and the poles must not crash or invent a town.
    assert!(p.find(-48.9, -123.4).is_none_or(|p| p.city.is_empty()));
    let _ = (p.find(90.0, 0.0), p.find(-90.0, 180.0), p.find(0.0, 180.0));
}
