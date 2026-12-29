//! What a photo says about itself: when, where, which camera, which way up.
use exif::{Exif, In, Tag, Value};
use std::io::Cursor;

#[derive(Default, Debug, Clone)]
pub struct Meta {
    pub taken: Option<i64>,
    pub gps: Option<(f64, f64)>,
    pub camera: String,
    pub orientation: u32,
    /// The small JPEG most cameras tuck inside the file.
    pub thumb: Option<Vec<u8>>,
}

pub fn read(bytes: &[u8]) -> Meta {
    let mut reader = exif::Reader::new();
    reader.continue_on_error(true);
    let exif = match reader.read_from_container(&mut Cursor::new(bytes)) {
        Ok(e) => e,
        Err(exif::Error::PartialResult(p)) => p.into_inner().0,
        Err(_) => return Meta { orientation: 1, ..Default::default() },
    };
    Meta {
        taken: [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime].iter().find_map(|t| crate::dates::parse_exif(&text(&exif, *t)?)),
        gps: gps(&exif),
        camera: camera(&exif),
        orientation: exif.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)).filter(|o| (1..=8).contains(o)).unwrap_or(1),
        thumb: thumb(&exif),
    }
}

fn text(exif: &Exif, tag: Tag) -> Option<String> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Ascii(v) => {
            let s = String::from_utf8_lossy(v.first()?).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
            (!s.is_empty()).then_some(s)
        }
        _ => None,
    }
}

fn camera(exif: &Exif) -> String {
    let make = text(exif, Tag::Make).unwrap_or_default();
    let model = text(exif, Tag::Model).unwrap_or_default();
    let brand = make.split_whitespace().next().unwrap_or("");
    if brand.is_empty() || model.to_lowercase().contains(&brand.to_lowercase()) {
        return model;
    }
    let mut b = brand.to_lowercase();
    if let Some(c) = b.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    format!("{b} {model}").trim().to_string()
}

fn gps(exif: &Exif) -> Option<(f64, f64)> {
    let part = |tag, rtag, neg: &str| -> Option<f64> {
        let Value::Rational(v) = &exif.get_field(tag, In::PRIMARY)?.value else { return None };
        let at = |i: usize| v.get(i).map_or(0.0, |r| if r.denom == 0 { 0.0 } else { r.to_f64() });
        let deg = at(0) + at(1) / 60.0 + at(2) / 3600.0;
        Some(if text(exif, rtag)?.eq_ignore_ascii_case(neg) { -deg } else { deg })
    };
    let la = part(Tag::GPSLatitude, Tag::GPSLatitudeRef, "S")?;
    let lo = part(Tag::GPSLongitude, Tag::GPSLongitudeRef, "W")?;
    // Phones without a fix write 0,0.
    (la.abs() <= 90.0 && lo.abs() <= 180.0 && (la != 0.0 || lo != 0.0)).then_some((la, lo))
}

fn thumb(exif: &Exif) -> Option<Vec<u8>> {
    let n = |t| exif.get_field(t, In::THUMBNAIL)?.value.get_uint(0).map(|v| v as usize);
    let at = n(Tag::JPEGInterchangeFormat)?;
    let len = n(Tag::JPEGInterchangeFormatLength)?;
    exif.buf().get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
}
