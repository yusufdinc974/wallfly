//! Decides where every photo hangs. Pure arithmetic: no pixels, no clock.
use crate::dates;
use crate::library::{Photo, State};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Order {
    Time,
    Colour,
    Place,
    Folder,
}

impl Order {
    pub const ALL: [Self; 4] = [Self::Time, Self::Colour, Self::Place, Self::Folder];
    pub fn label(self) -> &'static str {
        ["Time", "Color", "Place", "Folder"][self as usize]
    }
}

/// A titled block of photos: a year, a country, a folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    pub count: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Default, Debug, Clone)]
pub struct Layout {
    /// Top-left corner of each photo's one-by-one cell; `None` when not shown.
    pub cells: Vec<Option<[f32; 2]>>,
    /// Shown photos in reading order.
    pub sequence: Vec<u32>,
    pub sections: Vec<Section>,
    pub w: f32,
    pub h: f32,
}

/// Photos that match every word typed. Words match from their start, so
/// "mar" finds March and Marrakesh but not Denmark.
pub fn matching(photos: &[Photo], query: &str) -> Vec<u32> {
    let q = crate::library::plain(query);
    let terms: Vec<String> = q.split_whitespace().map(|t| format!(" {t}")).collect();
    let hit = |p: &Photo| p.state != State::Gone && terms.iter().all(|t| p.words.contains(t.as_str()));
    photos.iter().enumerate().filter(|(_, p)| hit(p)).map(|(i, _)| i as u32).collect()
}

/// `aspect` is the window's width over height; the wall takes the same shape.
pub fn arrange(photos: &[Photo], mut ids: Vec<u32>, order: Order, aspect: f32) -> Layout {
    let p = |id: &u32| &photos[*id as usize];
    let mut cells = vec![None; photos.len()];
    if ids.is_empty() {
        return Layout { cells, w: 1.0, h: 1.0, ..Default::default() };
    }
    if order == Order::Colour {
        return rainbow(photos, ids, cells, aspect);
    }
    let title = |id: &u32| -> String {
        let p = p(id);
        match order {
            Order::Time => dates::civil(p.taken).0.to_string(),
            Order::Place if p.country.is_empty() => "Somewhere".into(),
            Order::Place => p.country.clone(),
            _ => p.folder(),
        }
    };
    match order {
        Order::Time => ids.sort_by_key(|i| (p(i).taken, *i)),
        // Biggest country first; "Somewhere" (no location) last; towns together.
        Order::Place => {
            let mut size = std::collections::HashMap::<&str, usize>::new();
            ids.iter().for_each(|i| *size.entry(p(i).country.as_str()).or_default() += 1);
            // Rank the few hundred towns once, so sorting compares numbers.
            type Town<'a> = (&'a str, &'a str, &'a str);
            let town = |i: &u32| -> Town { (&p(i).country, &p(i).region, &p(i).city) };
            let mut towns: Vec<Town> = ids.iter().map(town).collect::<std::collections::HashSet<_>>().into_iter().collect();
            towns.sort_unstable_by_key(|t| (t.0.is_empty(), std::cmp::Reverse(size[t.0]), *t));
            let rank: std::collections::HashMap<Town, usize> = towns.into_iter().enumerate().map(|(i, t)| (t, i)).collect();
            ids.sort_by_cached_key(|i| (rank[&town(i)], p(i).taken, *i));
        }
        _ => {
            let mut dirs: Vec<_> = ids.iter().map(|i| p(i).path.parent()).collect::<std::collections::HashSet<_>>().into_iter().collect();
            dirs.sort_unstable();
            let rank: std::collections::HashMap<_, usize> = dirs.into_iter().enumerate().map(|(i, d)| (d, i)).collect();
            ids.sort_by_cached_key(|i| (rank[&p(i).path.parent()], p(i).taken, *i));
        }
    }
    let same = |a: &u32, b: &u32| match order {
        Order::Time => dates::civil(p(a).taken).0 == dates::civil(p(b).taken).0,
        Order::Place => p(a).country == p(b).country,
        _ => p(a).path.parent() == p(b).path.parent(),
    };
    let groups: Vec<&[u32]> = ids.chunk_by(same).collect();
    let sizes: Vec<usize> = groups.iter().map(|g| g.len()).collect();
    let (boxes, w, h) = shelves(&sizes, aspect);
    let mut sections = Vec::new();
    for (g, b) in groups.iter().zip(&boxes) {
        for (i, id) in g.iter().enumerate() {
            cells[*id as usize] = Some([b.x + (i % b.cols) as f32, b.y + (i / b.cols) as f32]);
        }
        sections.push(Section { title: title(&g[0]), count: g.len(), x: b.x, y: b.y, w: b.cols as f32, h: b.rows as f32 });
    }
    Layout { cells, sequence: ids, sections, w, h }
}

struct Block {
    x: f32,
    y: f32,
    cols: usize,
    rows: usize,
}

/// Sets blocks side by side on shelves of equal height, trying many heights
/// and shelf counts, and keeps whichever shows photos largest in the window.
fn shelves(sizes: &[usize], aspect: f32) -> (Vec<Block>, f32, f32) {
    let total: usize = sizes.iter().sum();
    let most = (total as f32).sqrt() * 1.5 + 2.0;
    let mut best: Option<(f32, usize, f32)> = None;
    let mut rows = 1usize;
    while rows as f32 <= most {
        let cols: Vec<usize> = sizes.iter().map(|n| n.div_ceil(rows)).collect();
        let (gap, head) = spacing(rows);
        let line: f32 = cols.iter().map(|c| *c as f32 + gap).sum();
        let mut last = f32::INFINITY;
        for shelves in 1..=sizes.len().min(400) {
            // Slightly wider than an even split, since shelves never fill up.
            let widest = cols.iter().max().map_or(1.0, |c| *c as f32);
            let limit = (line / shelves as f32 * 1.04 + gap).max(widest + gap);
            if limit >= last {
                break;
            }
            last = limit;
            let (w, h) = place(&cols, rows, limit, gap, head, |_, _, _| {});
            let fit = (aspect / w).min(1.0 / h);
            if best.is_none_or(|b| fit > b.0) {
                best = Some((fit, rows, limit));
            }
            if h * aspect > w * 3.0 {
                break;
            }
        }
        rows += (rows / 12).max(1);
    }
    let (_, rows, limit) = best.unwrap_or((0.0, 1, f32::MAX));
    let cols: Vec<usize> = sizes.iter().map(|n| n.div_ceil(rows)).collect();
    let (gap, head) = spacing(rows);
    let mut out = Vec::new();
    let (w, h) = place(&cols, rows, limit, gap, head, |i, x, y| {
        out.push(Block { x, y, cols: cols[i], rows: sizes[i].div_ceil(cols[i]) });
    });
    (out, w, h)
}

/// Blank wall above each block, where its title goes.
pub const HEAD_MIN: f32 = 0.8;

fn spacing(rows: usize) -> (f32, f32) {
    let r = rows as f32;
    ((r * 0.05).max(0.5), (r * 0.13).max(HEAD_MIN))
}

fn place(cols: &[usize], rows: usize, limit: f32, gap: f32, head: f32, mut put: impl FnMut(usize, f32, f32)) -> (f32, f32) {
    let (mut x, mut y, mut w) = (0.0f32, head, 0.0f32);
    for (i, c) in cols.iter().enumerate() {
        if x > 0.0 && x + *c as f32 > limit {
            x = 0.0;
            y += rows as f32 + head;
        }
        put(i, x, y);
        w = w.max(x + *c as f32);
        x += *c as f32 + gap;
    }
    (w, y + rows as f32)
}

/// One field of colour: hue runs left to right, light falls from top to
/// bottom, and greys stand together at the end.
fn rainbow(photos: &[Photo], mut ids: Vec<u32>, mut cells: Vec<Option<[f32; 2]>>, aspect: f32) -> Layout {
    let c = |i: u32| photos[i as usize].colour;
    let grey = |i: u32| c(i)[1] < 0.03;
    // Start the circle between pink and red, where the eye sees a seam least.
    let hue = |i: u32| (c(i)[2] - 5.0).rem_euclid(360.0);
    ids.sort_by(|a, b| grey(*a).cmp(&grey(*b)).then(if grey(*a) && grey(*b) { std::cmp::Ordering::Equal } else { hue(*a).total_cmp(&hue(*b)) }).then(a.cmp(b)));
    let rows = ((ids.len() as f32 / aspect).sqrt().round() as usize).max(1);
    let split = ids.partition_point(|i| !grey(*i));
    let mut col = 0;
    let (colours, greys) = ids.split_at_mut(split);
    for part in [colours, greys] {
        for column in part.chunks_mut(rows) {
            column.sort_by(|a, b| c(*b)[0].total_cmp(&c(*a)[0]).then(a.cmp(b)));
            for (y, id) in column.iter().enumerate() {
                cells[*id as usize] = Some([col as f32, y as f32]);
            }
            col += 1;
        }
    }
    Layout { cells, sequence: ids, sections: Vec::new(), w: col as f32, h: rows as f32 }
}
