//! Finds photos on disk and turns them into thumbnails in the background.
//!
//! Three things happen after a folder is added, each visible on the wall:
//! 1. photos known from last time appear at once;
//! 2. a scan spots new, changed and deleted files;
//! 3. new files get a quick look (the preview the camera left inside), then a
//!    proper read. Photos on screen jump the queue.
use crate::cache::{Cache, Record};
use crate::decode::{self, TINY_BYTES};
use crate::{dates, meta, places};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// Found on disk, nothing read yet.
    New,
    /// Has its facts and the camera's own preview.
    Quick,
    Ready,
    /// Could not be read, or no longer on disk. Not shown.
    Gone,
}

#[derive(Clone, Debug)]
pub struct Photo {
    pub path: PathBuf,
    pub bytes: u64,
    pub mtime: i64,
    pub state: State,
    pub size: (u32, u32),
    /// Best known date, and whether it is better than the file's own.
    pub taken: i64,
    pub dated: bool,
    pub camera: String,
    pub city: String,
    pub region: String,
    pub country: String,
    pub colour: [f32; 3],
    pub star: bool,
    pub thumbs: (u64, u32, u32),
    /// Lower-case words that search looks through, each after a space.
    pub words: String,
}

impl Photo {
    pub fn aspect(&self) -> f32 {
        if self.size.0 == 0 || self.size.1 == 0 { 1.0 } else { (self.size.0 as f32 / self.size.1 as f32).clamp(0.05, 20.0) }
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn folder(&self) -> String {
        self.path.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned()
    }

    /// "Kadikoy, Istanbul, Türkiye", or as much of it as is known.
    pub fn place(&self) -> String {
        [&self.city, &self.region, &self.country].into_iter().filter(|s| !s.is_empty()).map(String::as_str).collect::<Vec<_>>().join(", ")
    }

    fn describe(&mut self) {
        let (y, m, _) = dates::civil(self.taken);
        let shape = match self.aspect() {
            a if a > 2.2 => "panorama",
            a if a > 1.05 => "landscape",
            a if a < 0.95 => "portrait",
            _ => "square",
        };
        let raw = format!(
            "{} {y} {} {} {} {} {} {} {} {shape} {}",
            self.name(),
            dates::MONTHS[m as usize - 1],
            self.city,
            self.region,
            self.country,
            self.camera,
            if self.state == State::Ready { decode::colour_name(self.colour) } else { "" },
            self.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            if self.star { "starred" } else { "" },
        );
        self.words = plain(&raw);
    }
}

/// Lower case, accents dropped, everything that is not a letter or digit
/// turned into a space: what search compares.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 1);
    out.push(' ');
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ę' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'ı' | 'ī' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'ū' => 'u',
            'ç' | 'ć' | 'č' => 'c',
            'ğ' => 'g',
            'ş' | 'ś' | 'š' => 's',
            'ñ' | 'ń' => 'n',
            'ž' | 'ż' | 'ź' => 'z',
            'ł' => 'l',
            '\u{300}'..='\u{36f}' => continue,
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        if c != ' ' || !out.ends_with(' ') {
            out.push(c);
        }
    }
    out
}

struct Job {
    id: u32,
    path: PathBuf,
    bytes: u64,
    mtime: i64,
}

#[derive(Default)]
struct Queue {
    urgent: Vec<u32>,
    quick: VecDeque<u32>,
    full: VecDeque<u32>,
    jobs: HashMap<u32, Job>,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    stop: AtomicBool,
    cache: Mutex<Cache>,
    left: AtomicUsize,
}

enum Msg {
    Found {
        gen_: u32,
        files: Vec<(PathBuf, u64, i64)>,
    },
    Scanned {
        gen_: u32,
        roots: Vec<PathBuf>,
        in_cloud: usize,
    },
    Quick {
        id: u32,
        meta: meta::Meta,
        tiny: Vec<u8>,
    },
    Done {
        id: u32,
        rec: Record,
        tiny: Vec<u8>,
    },
    /// Read fine, but the thumbnails could not be kept: a full disk, mostly.
    Unsaved {
        id: u32,
        rec: Record,
        tiny: Vec<u8>,
        why: String,
    },
}

pub struct Library {
    pub photos: Vec<Photo>,
    /// Tiny thumbnails of all photos back to back, by photo number.
    pub tinies: Vec<u8>,
    pub roots: Vec<PathBuf>,
    pub pack: PathBuf,
    pub scanning: bool,
    /// Something the user should know, once.
    pub trouble: Option<String>,
    warned: bool,
    /// Photos left alone because opening them would download them.
    pub in_cloud: usize,
    /// Counts up whenever photos appear, vanish or learn something new.
    pub revision: u64,
    by_path: HashMap<PathBuf, u32>,
    known: HashMap<PathBuf, Record>,
    known_tinies: Vec<u8>,
    seen: HashSet<u32>,
    stars: HashSet<PathBuf>,
    data_dir: PathBuf,
    shared: Arc<Shared>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    gen_: u32,
    ctx: Option<egui::Context>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Library {
    pub fn open(cache_dir: &Path, data_dir: &Path, ctx: Option<egui::Context>) -> std::io::Result<Self> {
        let (cache, mut known) = Cache::open(cache_dir)?;
        let known_tinies = crate::cache::read_tinies(&cache.tiny_path()).unwrap_or_default();
        known.retain(|_, r| r.x || (r.n as usize + 1) * TINY_BYTES <= known_tinies.len());
        let stars = std::fs::read(data_dir.join("stars.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let (tx, rx) = channel();
        let pack = cache.pack_path();
        let shared = Arc::new(Shared { queue: Mutex::default(), wake: Condvar::new(), stop: AtomicBool::new(false), cache: Mutex::new(cache), left: AtomicUsize::new(0) });
        // One core stays free, so the wall keeps moving while photos load.
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).max(1);
        let threads = (0..workers)
            .map(|_| {
                let (shared, tx, ctx) = (shared.clone(), tx.clone(), ctx.clone());
                std::thread::spawn(move || work(&shared, &tx, ctx.as_ref()))
            })
            .collect();
        Ok(Self {
            photos: Vec::new(),
            tinies: Vec::new(),
            roots: Vec::new(),
            pack,
            scanning: false,
            trouble: None,
            warned: false,
            in_cloud: 0,
            revision: 0,
            by_path: HashMap::new(),
            known,
            known_tinies,
            seen: HashSet::new(),
            stars,
            data_dir: data_dir.to_path_buf(),
            shared,
            tx,
            rx,
            gen_: 0,
            ctx,
            threads,
        })
    }

    /// Photos still waiting for their proper read.
    pub fn left(&self) -> usize {
        self.shared.left.load(Ordering::Relaxed)
    }

    /// Shows these folders, and only these. Known photos appear at once.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        // A folder inside another one is already covered by it.
        let mut keep: Vec<PathBuf> = Vec::new();
        for r in roots {
            if !keep.iter().any(|k| r.starts_with(k)) {
                keep.retain(|k| !k.starts_with(&r));
                keep.push(r);
            }
        }
        self.roots = keep;
        for id in 0..self.photos.len() {
            if !self.covered(&self.photos[id].path) {
                self.hide(id as u32);
            }
        }
        let mut old: Vec<Record> = self.known.values().filter(|r| !r.x && self.covered(&r.p)).cloned().collect();
        old.sort_unstable_by_key(|r| r.n);
        for r in old {
            self.adopt(r);
        }
        self.revision += 1;
        self.rescan();
    }

    fn covered(&self, p: &Path) -> bool {
        self.roots.iter().any(|r| p.starts_with(r))
    }

    pub fn rescan(&mut self) {
        self.gen_ += 1;
        self.scanning = true;
        self.seen.clear();
        let (roots, tx, gen_, ctx) = (self.roots.clone(), self.tx.clone(), self.gen_, self.ctx.clone());
        std::thread::spawn(move || scan(roots, gen_, &tx, ctx.as_ref()));
    }

    fn hide(&mut self, id: u32) {
        let p = &mut self.photos[id as usize];
        if p.state != State::Gone {
            p.state = State::Gone;
            self.revision += 1;
        }
        if self.shared.queue.lock().unwrap().jobs.remove(&id).is_some() {
            self.shared.left.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn slot(&mut self, path: &Path) -> u32 {
        if let Some(id) = self.by_path.get(path) {
            return *id;
        }
        let id = self.photos.len() as u32;
        self.by_path.insert(path.to_path_buf(), id);
        self.photos.push(Photo {
            path: path.to_path_buf(),
            bytes: 0,
            mtime: 0,
            state: State::Gone,
            size: (0, 0),
            taken: 0,
            dated: false,
            camera: String::new(),
            city: String::new(),
            region: String::new(),
            country: String::new(),
            colour: [0.2, 0.0, 0.0],
            star: self.stars.contains(path),
            thumbs: (0, 0, 0),
            words: String::new(),
        });
        self.tinies.extend(std::iter::repeat_n(26, TINY_BYTES));
        id
    }

    fn adopt(&mut self, r: Record) -> u32 {
        let id = self.slot(&r.p);
        let at = r.n as usize * TINY_BYTES;
        if let Some(t) = self.known_tinies.get(at..at + TINY_BYTES) {
            self.tinies[id as usize * TINY_BYTES..][..TINY_BYTES].copy_from_slice(t);
        }
        self.learn(id, &r);
        id
    }

    fn learn(&mut self, id: u32, r: &Record) {
        let p = &mut self.photos[id as usize];
        (p.bytes, p.mtime, p.size, p.colour, p.thumbs) = (r.s, r.m, r.d, r.k, r.o);
        p.state = if r.x { State::Gone } else { State::Ready };
        p.dated = r.t.is_some();
        p.taken = r.t.unwrap_or(r.m);
        p.camera.clone_from(&r.c);
        locate(p, r.g);
        p.describe();
    }

    /// Takes in what the background threads finished. Returns the photos whose
    /// tiny thumbnail changed.
    pub fn poll(&mut self) -> Vec<u32> {
        let mut changed = Vec::new();
        for _ in 0..4096 {
            let Ok(msg) = self.rx.try_recv() else { break };
            match msg {
                Msg::Found { gen_, files } if gen_ == self.gen_ => self.found(files),
                Msg::Scanned { gen_, roots, in_cloud } if gen_ == self.gen_ => {
                    self.in_cloud = in_cloud;
                    self.scanning = false;
                    // Only folders that could be opened prove a photo is gone:
                    // an unplugged drive must not empty the wall for good.
                    for id in 0..self.photos.len() as u32 {
                        let path = &self.photos[id as usize].path;
                        if !self.seen.contains(&id) && (roots.iter().any(|r| path.starts_with(r)) || !path.exists()) {
                            self.hide(id);
                        }
                    }
                }
                Msg::Found { .. } | Msg::Scanned { .. } => {}
                Msg::Quick { id, meta, tiny } => {
                    let p = &mut self.photos[id as usize];
                    if p.state != State::New {
                        continue;
                    }
                    p.state = State::Quick;
                    p.dated |= meta.taken.is_some();
                    p.taken = meta.taken.unwrap_or(p.taken);
                    p.camera = meta.camera;
                    p.colour = decode::main_colour(&tiny);
                    locate(p, meta.gps);
                    p.describe();
                    self.tinies[id as usize * TINY_BYTES..][..TINY_BYTES].copy_from_slice(&tiny);
                    changed.push(id);
                    self.revision += 1;
                }
                Msg::Unsaved { id, rec, tiny, why } => {
                    // Still worth showing, from its tiny thumbnail and the file itself.
                    self.learn(id, &rec);
                    self.photos[id as usize].state = State::Quick;
                    self.tinies[id as usize * TINY_BYTES..][..TINY_BYTES].copy_from_slice(&tiny);
                    changed.push(id);
                    self.revision += 1;
                    if !std::mem::replace(&mut self.warned, true) {
                        self.trouble = Some(format!("Cannot save thumbnails: {why}"));
                    }
                }
                Msg::Done { id, rec, tiny } => {
                    let p = &self.photos[id as usize];
                    let current = p.state != State::Gone && p.bytes == rec.s && p.mtime == rec.m;
                    if current {
                        self.learn(id, &rec);
                        if !rec.x {
                            self.tinies[id as usize * TINY_BYTES..][..TINY_BYTES].copy_from_slice(&tiny);
                            changed.push(id);
                        }
                        self.revision += 1;
                    }
                    let at = rec.n as usize * TINY_BYTES;
                    if !rec.x {
                        if self.known_tinies.len() < at + TINY_BYTES {
                            self.known_tinies.resize(at + TINY_BYTES, 0);
                        }
                        self.known_tinies[at..at + TINY_BYTES].copy_from_slice(&tiny);
                    }
                    self.known.insert(rec.p.clone(), rec);
                }
            }
        }
        changed
    }

    fn found(&mut self, files: Vec<(PathBuf, u64, i64)>) {
        let mut jobs = Vec::new();
        for (path, bytes, mtime) in files {
            let known = self.known.get(&path).filter(|r| r.s == bytes && r.m == mtime).cloned();
            let id = if let Some(r) = known {
                let id = self.slot(&path);
                if !r.x && self.photos[id as usize].state != State::Ready {
                    self.adopt(r);
                    self.revision += 1;
                }
                id
            } else {
                let id = self.slot(&path);
                let p = &mut self.photos[id as usize];
                let busy = matches!(p.state, State::New | State::Quick) && p.bytes == bytes && p.mtime == mtime;
                if !busy {
                    (p.bytes, p.mtime, p.state) = (bytes, mtime, State::New);
                    let name = dates::from_filename(&p.name());
                    p.dated = name.is_some();
                    p.taken = name.unwrap_or(mtime);
                    p.describe();
                    jobs.push(Job { id, path, bytes, mtime });
                    self.revision += 1;
                }
                id
            };
            self.seen.insert(id);
        }
        if jobs.is_empty() {
            return;
        }
        let mut q = self.shared.queue.lock().unwrap();
        for j in jobs {
            q.quick.push_back(j.id);
            q.full.push_back(j.id);
            if q.jobs.insert(j.id, j).is_none() {
                self.shared.left.fetch_add(1, Ordering::Relaxed);
            }
        }
        drop(q);
        self.shared.wake.notify_all();
    }

    /// Photos the user is looking at right now: read these first.
    pub fn hurry(&self, ids: Vec<u32>) {
        if !ids.is_empty() || self.left() > 0 {
            self.shared.queue.lock().unwrap().urgent = ids;
            self.shared.wake.notify_all();
        }
    }

    pub fn toggle_star(&mut self, id: u32) {
        let p = &mut self.photos[id as usize];
        p.star = !p.star;
        p.describe();
        if p.star {
            self.stars.insert(p.path.clone());
        } else {
            self.stars.remove(&p.path);
        }
        self.revision += 1;
        // Written beside, then swapped in, so a crash cannot lose the list.
        let (tmp, dst) = (self.data_dir.join("stars.tmp"), self.data_dir.join("stars.json"));
        let _ = std::fs::create_dir_all(&self.data_dir);
        if let Ok(b) = serde_json::to_vec(&self.stars)
            && std::fs::write(&tmp, b).is_ok()
        {
            let _ = std::fs::rename(tmp, dst);
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        {
            // Under the lock, or a worker about to sleep could miss the news.
            let _q = self.shared.queue.lock();
            self.shared.stop.store(true, Ordering::Relaxed);
        }
        self.shared.wake.notify_all();
        // Each finishes the photo in hand, so the cache is whole when we leave.
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn locate(p: &mut Photo, gps: Option<(f64, f64)>) {
    if let Some(at) = gps.and_then(|(la, lo)| places::places().find(la, lo)) {
        (p.city, p.region, p.country) = (at.city, at.region, at.country);
    } else {
        p.city.clear();
        p.region.clear();
        p.country.clear();
    }
}

fn scan(roots: Vec<PathBuf>, gen_: u32, tx: &Sender<Msg>, ctx: Option<&egui::Context>) {
    let mut ok = Vec::new();
    let mut in_cloud = 0;
    for root in roots {
        let mut batch = Vec::new();
        let mut clean = std::fs::read_dir(&root).is_ok();
        let walk = walkdir::WalkDir::new(&root).into_iter().filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            e.depth() == 0 || !(n.starts_with('.') || (e.file_type().is_dir() && (n.starts_with('$') || n == "node_modules" || n == "AppData")))
        });
        for e in walk {
            let Ok(e) = e else {
                clean = false;
                continue;
            };
            let ext = e.path().extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if !e.file_type().is_file() || !decode::EXTENSIONS.contains(&ext.as_str()) {
                continue;
            }
            let Ok(m) = e.metadata() else {
                clean = false;
                continue;
            };
            if only_in_cloud(&m) {
                in_cloud += 1;
                continue;
            }
            // Tiny files are icons and web leftovers, not photos.
            if m.len() < 2048 {
                continue;
            }
            let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            batch.push((e.into_path(), m.len(), t));
            if batch.len() >= 1000 && tx.send(Msg::Found { gen_, files: std::mem::take(&mut batch) }).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::Found { gen_, files: batch });
        if clean {
            ok.push(root);
        }
    }
    let _ = tx.send(Msg::Scanned { gen_, roots: ok, in_cloud });
    if let Some(c) = ctx {
        c.request_repaint();
    }
}

/// OneDrive and friends list files that are not really here. Reading one
/// downloads it, and reading fifty thousand would download them all.
#[cfg(windows)]
fn only_in_cloud(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    m.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

/// iCloud keeps such files as empty shells: a size, but no blocks on disk.
#[cfg(target_os = "macos")]
fn only_in_cloud(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    m.len() > 0 && m.blocks() == 0
}

#[cfg(not(any(windows, target_os = "macos")))]
fn only_in_cloud(_: &std::fs::Metadata) -> bool {
    false
}

fn work(shared: &Shared, tx: &Sender<Msg>, ctx: Option<&egui::Context>) {
    loop {
        let (job, quick) = {
            let mut q = shared.queue.lock().unwrap();
            loop {
                if shared.stop.load(Ordering::Relaxed) {
                    return;
                }
                let mut pick = None;
                while let Some(id) = q.urgent.pop() {
                    if let Some(j) = q.jobs.remove(&id) {
                        pick = Some((j, false));
                        break;
                    }
                }
                while pick.is_none()
                    && let Some(id) = q.quick.pop_front()
                {
                    if let Some(j) = q.jobs.get(&id) {
                        pick = Some((Job { id, path: j.path.clone(), bytes: j.bytes, mtime: j.mtime }, true));
                    }
                }
                while pick.is_none()
                    && let Some(id) = q.full.pop_front()
                {
                    pick = q.jobs.remove(&id).map(|j| (j, false));
                }
                match pick {
                    Some(p) => break p,
                    None => q = shared.wake.wait(q).unwrap(),
                }
            }
        };
        let sent = if quick {
            quick_look(&job).is_none_or(|(meta, tiny)| tx.send(Msg::Quick { id: job.id, meta, tiny }).is_ok())
        } else {
            // A hostile or broken file may trip a decoder; it must cost one
            // photo, not the thread.
            let r = std::panic::catch_unwind(|| full_read(&job)).unwrap_or(Read::Bad);
            let ok = finish(shared, tx, &job, r);
            shared.left.fetch_sub(1, Ordering::Relaxed);
            ok
        };
        if !sent {
            return;
        }
        if let Some(c) = ctx {
            c.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
}

/// Reads only the start of the file, where cameras keep a small preview.
fn quick_look(job: &Job) -> Option<(meta::Meta, Vec<u8>)> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(&job.path).ok()?.take(128 << 10).read_to_end(&mut head).ok()?;
    if decode::kind(&head) != decode::Kind::Jpeg {
        return None;
    }
    std::panic::catch_unwind(|| {
        let mut m = meta::read(&head);
        let tiny = decode::tiny_only(&m.thumb.take()?, m.orientation).ok()?;
        Some((m, tiny))
    })
    .ok()?
}

enum Read {
    Good(Box<(meta::Meta, decode::Thumbs)>),
    /// Not a picture we can read. Remembered, so it is not tried again.
    Bad,
    /// The disk said no. Tried again next time.
    Unread,
}

fn full_read(job: &Job) -> Read {
    let Ok(b) = std::fs::read(&job.path) else { return Read::Unread };
    let m = meta::read(&b);
    match decode::thumbs(&b, m.orientation) {
        Ok(t) => Read::Good(Box::new((m, t))),
        Err(_) => Read::Bad,
    }
}

fn finish(shared: &Shared, tx: &Sender<Msg>, job: &Job, r: Read) -> bool {
    let mut rec = Record { p: job.path.clone(), s: job.bytes, m: job.mtime, d: (0, 0), t: None, g: None, c: String::new(), k: [0.0; 3], o: (0, 0, 0), n: 0, x: true };
    let mut tiny = Vec::new();
    match r {
        Read::Good(b) => {
            let (m, t) = *b;
            rec.x = false;
            rec.d = t.full;
            rec.t = m.taken.or_else(|| dates::from_filename(&job.path.file_name().unwrap_or_default().to_string_lossy()));
            rec.g = m.gps;
            rec.c = m.camera;
            rec.k = decode::main_colour(&t.tiny);
            let kept = shared.cache.lock().unwrap().add(&mut rec, &t.tiny, &t.small, &t.large);
            if let Err(e) = kept {
                return tx.send(Msg::Unsaved { id: job.id, rec, tiny: t.tiny, why: e.to_string() }).is_ok();
            }
            tiny = t.tiny;
        }
        Read::Bad => {
            let _ = shared.cache.lock().unwrap().add(&mut rec, &[], &[], &[]);
        }
        Read::Unread => {}
    }
    tx.send(Msg::Done { id: job.id, rec, tiny }).is_ok()
}
