//! Small calendar helpers. Times are "local seconds": what the camera's clock
//! said, counted from 1970 with no time zone, because that is all EXIF knows.

pub const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// (year, month 1-12, day 1-31)
pub fn civil(secs: i64) -> (i64, u32, u32) {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

pub fn make(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let len = match mo {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    let ok = (1826..=2100).contains(&y) && (1..=len).contains(&d) && (0..24).contains(&h) && (0..60).contains(&mi) && (0..=60).contains(&s);
    ok.then(|| days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s)
}

/// EXIF style `2023:05:14 18:03:22`; also accepts `-` and `T`.
pub fn parse_exif(s: &str) -> Option<i64> {
    let mut n = s.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse::<i64>().ok());
    let mut next = || n.next().flatten();
    let (y, m, d) = (next()?, next()?, next()?);
    make(y, m, d, next().unwrap_or(0), next().unwrap_or(0), next().unwrap_or(0))
}

/// Finds the date phones and chat apps put in file names:
/// `IMG_20230514_180322`, `IMG-20230514-WA0001`, `2023-05-14 18.03.22`.
pub fn from_filename(name: &str) -> Option<i64> {
    let b = name.as_bytes();
    let num = |i: usize, n: usize| -> Option<i64> {
        let s = b.get(i..i + n)?;
        s.iter().all(u8::is_ascii_digit).then(|| s.iter().fold(0, |a, c| a * 10 + i64::from(c - b'0')))
    };
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let is_sep = |i: usize| b.get(i).is_some_and(|c| b"-_. ".contains(c));
    for i in 0..b.len() {
        if i > 0 && digit(i - 1) {
            continue;
        }
        let Some(y) = num(i, 4).filter(|y| (1990..=2100).contains(y)) else { continue };
        let (m, d, end) = if is_sep(i + 4) && is_sep(i + 7) { (num(i + 5, 2), num(i + 8, 2), i + 10) } else { (num(i + 4, 2), num(i + 6, 2), i + 8) };
        let (Some(m), Some(d)) = (m, d) else { continue };
        let packed_time = digit(end) && num(end, 6).is_some() && !digit(end + 6);
        if digit(end) && !packed_time {
            continue;
        }
        let Some(day) = make(y, m, d, 0, 0, 0) else { continue };
        let t = if packed_time { end } else { end + 1 };
        let time = if num(t, 6).is_some() {
            (num(t, 2), num(t + 2, 2), num(t + 4, 2))
        } else if is_sep(t + 2) && is_sep(t + 5) {
            (num(t, 2), num(t + 3, 2), num(t + 6, 2))
        } else {
            (None, None, None)
        };
        if let (Some(h), Some(mi), Some(s)) = time
            && let Some(full) = make(y, m, d, h, mi, s)
        {
            return Some(full);
        }
        return Some(day);
    }
    None
}

/// `14 May 2023, 18:03`
pub fn pretty(secs: i64) -> String {
    let (y, m, d) = civil(secs);
    let t = secs.rem_euclid(86_400);
    format!("{d} {} {y}, {:02}:{:02}", MONTHS[m as usize - 1], t / 3600, t / 60 % 60)
}
