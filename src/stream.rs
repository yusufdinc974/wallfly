//! Background readers that bring pictures from disk as the view needs them.
use crate::cache::PackReader;
use crate::decode::{self, Mips};
use crate::meta;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum What {
    Small,
    Large,
    /// About as sharp as a screen.
    View,
    /// Every pixel in the file.
    Full,
}

#[derive(Clone, Debug)]
pub struct Want {
    pub id: u32,
    pub what: What,
    pub thumbs: (u64, u32, u32),
    /// Only needed for `View` and `Full`.
    pub path: PathBuf,
}

pub struct Loaded {
    pub id: u32,
    pub what: What,
    pub mips: Option<Mips>,
}

#[derive(Default)]
struct Desk {
    /// Most wanted last.
    wanted: Vec<Want>,
    busy: HashSet<(u32, What)>,
    failed: HashSet<(u32, What)>,
    stop: bool,
}

pub struct Stream {
    desk: Arc<(Mutex<Desk>, Condvar)>,
    rx: Receiver<Loaded>,
}

/// Long side of a `View`. Just under half of a 12-megapixel photo's 4032, so
/// its JPEG can be decoded at half size, twice as fast.
pub const VIEW_SIDE: u32 = 1920;
pub const TILE_MIPS: u32 = 3;

impl Stream {
    pub fn new(threads: usize, pack: PathBuf, max_side: u32, ctx: egui::Context) -> Self {
        let desk: Arc<(Mutex<Desk>, Condvar)> = Arc::default();
        let (tx, rx) = channel();
        for _ in 0..threads {
            let (desk, tx, pack, ctx) = (desk.clone(), tx.clone(), pack.clone(), ctx.clone());
            std::thread::spawn(move || run(&desk, &tx, &pack, max_side, &ctx));
        }
        Self { desk, rx }
    }

    /// Replaces the wish list. Most wanted first.
    pub fn want(&self, mut list: Vec<Want>) {
        let mut d = self.desk.0.lock().unwrap();
        list.retain(|w| !d.busy.contains(&(w.id, w.what)) && !d.failed.contains(&(w.id, w.what)));
        list.reverse();
        let any = !list.is_empty();
        d.wanted = list;
        drop(d);
        if any {
            self.desk.1.notify_all();
        }
    }

    pub fn take(&self) -> Option<Loaded> {
        let l = self.rx.try_recv().ok()?;
        self.desk.0.lock().unwrap().busy.remove(&(l.id, l.what));
        Some(l)
    }

    /// Nothing wanted and nothing on its way.
    pub fn idle(&self) -> bool {
        let d = self.desk.0.lock().unwrap();
        d.wanted.is_empty() && d.busy.is_empty()
    }

    /// Gives pictures that failed another chance, after files changed.
    pub fn forgive(&self) {
        self.desk.0.lock().unwrap().failed.clear();
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.desk.0.lock().unwrap().stop = true;
        self.desk.1.notify_all();
    }
}

fn run(desk: &(Mutex<Desk>, Condvar), tx: &Sender<Loaded>, pack: &std::path::Path, max_side: u32, ctx: &egui::Context) {
    let mut reader = PackReader::open(pack).ok();
    loop {
        let w = {
            let mut d = desk.0.lock().unwrap();
            loop {
                if d.stop {
                    return;
                }
                if let Some(w) = d.wanted.pop() {
                    d.busy.insert((w.id, w.what));
                    break w;
                }
                d = desk.1.wait(d).unwrap();
            }
        };
        let mips = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(&w, reader.as_mut(), max_side))).ok().flatten();
        if mips.is_none() {
            desk.0.lock().unwrap().failed.insert((w.id, w.what));
        }
        if tx.send(Loaded { id: w.id, what: w.what, mips }).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn load(w: &Want, reader: Option<&mut PackReader>, max_side: u32) -> Option<Mips> {
    let jpeg = match w.what {
        What::Small => reader?.small(w.thumbs).ok()?,
        What::Large => reader?.large(w.thumbs).ok()?,
        What::View | What::Full => {
            let b = std::fs::read(&w.path).ok()?;
            let o = meta::read(&b).orientation;
            let full = w.what == What::Full;
            let limit = if full { max_side } else { VIEW_SIDE };
            let mut img = decode::decode(&b, o, (!full).then_some(VIEW_SIDE)).ok()?.img;
            let long = img.w.max(img.h);
            // A little over is fine; resizing would only cost time.
            if long > max_side || long > limit + limit / 4 {
                let k = f64::from(limit) / f64::from(long);
                img = decode::resize(&img, (f64::from(img.w) * k).round() as u32, (f64::from(img.h) * k).round() as u32).ok()?;
            }
            return Some(decode::mips(&img, 16));
        }
    };
    let side = if w.what == What::Small { decode::SMALL } else { decode::LARGE };
    let img = decode::decode(&jpeg, 1, None).ok()?.img;
    (img.w == side && img.h == side).then(|| decode::mips(&img, TILE_MIPS))
}
