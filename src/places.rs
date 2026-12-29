//! Names the town for a coordinate, with no network.
//! City data: GeoNames (CC BY 4.0), packed into the program.
use std::collections::HashMap;
use std::io::Read;
use std::ops::Range;
use std::sync::OnceLock;

struct City {
    lat: f32,
    lon: f32,
    cc: [u8; 2],
    /// Rough radius in kilometres, from the population.
    reach: f32,
    region: u16,
    name: Range<u32>,
}

pub struct Places {
    text: String,
    regions: Vec<String>,
    cities: Vec<City>,
    /// The cities of each one-degree square.
    cells: HashMap<(i16, i16), Vec<u32>>,
    countries: HashMap<[u8; 2], &'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub city: String,
    /// State or province, when it is not named like the town.
    pub region: String,
    pub country: String,
}

pub fn places() -> &'static Places {
    static P: OnceLock<Places> = OnceLock::new();
    P.get_or_init(Places::load)
}

/// Further from any town than this, only the country is named.
const FAR_KM: f32 = 60.0;

impl Places {
    fn load() -> Self {
        let mut text = String::new();
        flate2::read::ZlibDecoder::new(&include_bytes!("../assets/cities.z")[..]).read_to_string(&mut text).expect("built-in city list");
        let mut cities = Vec::with_capacity(135_000);
        let mut cells: HashMap<(i16, i16), Vec<u32>> = HashMap::new();
        let mut lines = text.split_inclusive('\n');
        let head = lines.next().unwrap_or("");
        let regions = head.trim_end_matches('\n').split('\t').map(str::to_string).collect();
        let mut at = head.len();
        for line in lines {
            let mut f = line.trim_end_matches('\n').splitn(6, '\t');
            let num = |f: &mut std::str::SplitN<char>| f.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
            let (lat, lon) = (num(&mut f) / 1000.0, num(&mut f) / 1000.0);
            let cc = f.next().unwrap_or("").as_bytes();
            let (people, region) = (num(&mut f) * 100.0, num(&mut f) as u16);
            let end = (at + line.len() - 1) as u32;
            let start = end - f.next().unwrap_or("").len() as u32;
            if let [a, b] = *cc {
                cells.entry((lat.floor() as i16, lon.floor() as i16)).or_default().push(cities.len() as u32);
                cities.push(City { lat, lon, cc: [a, b], reach: (0.006 * people.sqrt()).min(25.0), region, name: start..end });
            }
            at += line.len();
        }
        let countries = include_str!("../assets/countries.tsv").lines().filter_map(|l| l.split_once('\t')).map(|(c, n)| ([c.as_bytes()[0], c.as_bytes()[1]], n)).collect();
        Self { text, regions, cities, cells, countries }
    }

    pub fn find(&self, lat: f64, lon: f64) -> Option<Place> {
        let (lat, lon) = (lat as f32, lon as f32);
        let k = lat.to_radians().cos().max(0.05);
        let km = |c: &City| {
            let dx = ((c.lon - lon + 540.0).rem_euclid(360.0) - 180.0) * k;
            (c.lat - lat).hypot(dx) * 111.2
        };
        // One degree of longitude shrinks towards the poles, so look wider there.
        let wide = (1.0 / k).ceil().min(8.0) as i16;
        for ring in [1i16, 4] {
            let mut best: Option<(f32, f32, &City)> = None;
            for y in -ring..=ring {
                for x in -ring * wide..=ring * wide {
                    let cell = (lat.floor() as i16 + y, (lon.floor() as i16 + x + 540).rem_euclid(360) - 180);
                    for c in self.cells.get(&cell).into_iter().flatten().map(|i| &self.cities[*i as usize]) {
                        let d = km(c);
                        // Without this, half of Rome would be in Vatican City.
                        if c.cc == *b"VA" && d > 0.5 {
                            continue;
                        }
                        // Distance from the edge of town, not its centre: a photo
                        // by the Bosphorus is from Istanbul, not from a suburb.
                        let edge = if c.cc == *b"VA" { -99.0 } else { d - c.reach };
                        if best.as_ref().is_none_or(|b| edge < b.0) {
                            best = Some((edge, d, c));
                        }
                    }
                }
            }
            if let Some((_, d, c)) = best {
                let country = self.countries.get(&c.cc).unwrap_or(&"Elsewhere").to_string();
                if d > FAR_KM {
                    return Some(Place { city: String::new(), region: String::new(), country });
                }
                let city = self.text[c.name.start as usize..c.name.end as usize].to_string();
                let region = self.regions.get(usize::from(c.region)).filter(|r| crate::library::plain(r) != crate::library::plain(&city)).cloned().unwrap_or_default();
                return Some(Place { city, region, country });
            }
        }
        None
    }
}
