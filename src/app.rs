//! The window: input, labels and the few controls that float over the wall.
use crate::arrange::{self, Layout, Order};
use crate::camera::{Camera, View};
use crate::dates;
use crate::library::{Library, State};
use crate::stream::{self, Stream, Want, What};
use crate::tour::{Act, FPS, Tour};
use crate::wall::{self, Flock, Globals, Wall};
use crate::{decode, system};
use eframe::egui_wgpu;
use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Key, Modifiers, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(serde::Serialize, serde::Deserialize)]
struct Settings {
    folders: Vec<PathBuf>,
    order: Order,
}

/// Where things are kept, so tests and tours can use their own places.
pub struct Homes {
    pub cache: PathBuf,
    pub config: PathBuf,
}

impl Homes {
    pub fn usual() -> Self {
        let or_here = |d: Option<PathBuf>| d.unwrap_or_else(|| PathBuf::from(".")).join("wallfly");
        // An override is handy for a portable copy on a USB stick.
        if let Some(d) = std::env::var_os("WALLFLY_HOME").map(PathBuf::from) {
            return Self { cache: d.join("cache"), config: d };
        }
        Self { cache: or_here(dirs::cache_dir()), config: or_here(dirs::config_dir()) }
    }
}

pub struct App {
    lib: Library,
    wall: Wall,
    tiles: Stream,
    views: Stream,
    cam: Camera,
    flock: Flock,
    layout: Layout,
    order: Order,
    query: String,
    config: PathBuf,

    /// The app's own clock, in seconds; tours can stop it.
    now: f64,
    last: Instant,
    set_off: f64,
    /// What the current layout was made from: revision, order, search, shape.
    made: Option<(u64, Order, String, i32)>,
    made_at: f64,
    seen_photos: bool,

    focus: Option<u32>,
    bound_for: Option<u32>,
    hover: Option<u32>,
    before: Option<View>,
    was_home: bool,
    drag: Vec<(f64, Vec2)>,
    tab: bool,
    tab_down: bool,
    help: bool,
    note: Option<(String, f64)>,
    tour: Option<Tour>,
    started: Instant,
    log: bool,
    costs: Vec<f64>,
}

const INK: Color32 = Color32::from_rgb(242, 240, 235);
const DIM: Color32 = Color32::from_rgb(150, 148, 144);
const GLASS: Color32 = Color32::from_rgba_premultiplied(20, 20, 22, 225);
const ACCENT: Color32 = Color32::from_rgb(255, 178, 62);
const WALL: Color32 = Color32::from_rgb(12, 12, 14);

fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, homes: Homes, folders: Vec<PathBuf>, tour: Option<Tour>) -> Result<Self, String> {
        style(&cc.egui_ctx);
        let rs = cc.wgpu_render_state.as_ref().ok_or("this computer has no usable graphics driver")?;
        let saved: Option<Settings> = std::fs::read(homes.config.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let order = saved.as_ref().map_or(Order::Time, |s| s.order);
        let roots = if folders.is_empty() { saved.map(|s| s.folders).unwrap_or_default() } else { folders };
        let mut lib = Library::open(&homes.cache, &homes.config, Some(cc.egui_ctx.clone())).map_err(|e| format!("cannot use {}: {e}", homes.cache.display()))?;
        if !roots.is_empty() {
            lib.set_roots(roots);
        }
        // Sized for the monitor, not the window, which may grow later.
        let screen = cc.egui_ctx.input(|i| i.viewport().monitor_size.map(|s| f64::from(s.x * s.y) * f64::from(i.pixels_per_point()).powi(2)));
        let wall = Wall::new(rs, screen.unwrap_or(0.0).clamp(1920.0 * 1080.0, 3840.0 * 2160.0));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let stream = |n: usize| Stream::new(n, lib.pack.clone(), wall.max_side, cc.egui_ctx.clone());
        let (tiles, views) = (stream((threads / 2).clamp(1, 4)), stream((threads / 2).clamp(1, 3)));
        let app = Self {
            tiles,
            views,
            lib,
            wall,
            cam: Camera::new(),
            flock: Flock::default(),
            layout: Layout::default(),
            order,
            query: String::new(),
            config: homes.config,
            now: 0.0,
            last: Instant::now(),
            set_off: -10.0,
            made: None,
            made_at: -10.0,
            seen_photos: false,
            focus: None,
            bound_for: None,
            hover: None,
            before: None,
            was_home: true,
            drag: Vec::new(),
            tab: false,
            tab_down: false,
            help: false,
            note: None,
            tour,
            started: Instant::now(),
            log: std::env::var_os("WALLFLY_LOG").is_some(),
            costs: Vec::new(),
        };
        Ok(app)
    }

    fn save(&self) {
        if self.tour.is_some() {
            return;
        }
        let s = Settings { folders: self.lib.roots.clone(), order: self.order };
        let _ = std::fs::create_dir_all(&self.config);
        if let Ok(b) = serde_json::to_vec_pretty(&s) {
            let _ = std::fs::write(self.config.join("settings.json"), b);
        }
    }

    fn add_folder(&mut self, dir: PathBuf) {
        let mut r = self.lib.roots.clone();
        r.push(dir);
        self.set_folders(r);
    }

    fn set_folders(&mut self, r: Vec<PathBuf>) {
        self.lib.set_roots(r);
        self.tiles.forgive();
        self.views.forgive();
        self.save();
    }

    fn pick_folder(&mut self) {
        if let Some(d) = rfd::FileDialog::new().set_title("Choose a folder of photos").pick_folder() {
            self.add_folder(d);
        }
    }

    fn set_order(&mut self, o: Order) {
        self.order = o;
        self.save();
    }

    // ---- places to look from ------------------------------------------------

    fn home(&self, ppp: f64) -> View {
        self.cam.fit(0.0, 0.0, f64::from(self.layout.w), f64::from(self.layout.h), (28.0 * ppp, 72.0 * ppp, 84.0 * ppp))
    }

    fn photo_view(&self, id: u32, ppp: f64) -> Option<View> {
        let c = self.layout.cells.get(id as usize).copied().flatten()?;
        let a = f64::from(self.lib.photos[id as usize].aspect());
        let (w, h) = if a > 1.0 { (1.0, 1.0 / a) } else { (a, 1.0) };
        let (x, y) = (f64::from(c[0]) + (1.0 - w) / 2.0, f64::from(c[1]) + (1.0 - h) / 2.0);
        // The shader trims the gap between tiles off each side.
        let k = 0.955;
        Some(self.cam.fit(x + w * (1.0 - k) / 2.0, y + h * (1.0 - k) / 2.0, w * k, h * k, (28.0 * ppp, 66.0 * ppp, 100.0 * ppp)))
    }

    fn go_home(&mut self, ppp: f64) {
        self.bound_for = None;
        self.before = None;
        let v = self.home(ppp);
        self.cam.fly(v);
    }

    fn visit(&mut self, id: u32, ppp: f64) {
        if let Some(v) = self.photo_view(id, ppp) {
            if self.focus.is_none() {
                self.before = Some(self.cam.view);
            }
            self.bound_for = Some(id);
            self.cam.fly(v);
        }
    }

    fn step_photo(&mut self, dir: Key, ppp: f64) {
        let Some(id) = self.bound_for.or(self.focus) else { return };
        let Some(i) = self.layout.sequence.iter().position(|s| *s == id) else { return };
        let to = match dir {
            Key::ArrowLeft => i.checked_sub(1).map(|i| self.layout.sequence[i]),
            Key::ArrowRight => self.layout.sequence.get(i + 1).copied(),
            _ => {
                let [x, y] = self.layout.cells[id as usize].unwrap_or_default();
                let s = if dir == Key::ArrowUp { -1.0 } else { 1.0 };
                self.photo_at(f64::from(x) + 0.5, f64::from(y + s) + 0.5)
            }
        };
        if let Some(to) = to {
            self.visit(to, ppp);
        }
    }

    /// The photo hanging at this spot on the wall.
    fn photo_at(&self, x: f64, y: f64) -> Option<u32> {
        let (cx, cy) = (x.floor() as f32, y);
        self.layout.sequence.iter().copied().find(|id| {
            self.layout.cells[*id as usize].is_some_and(|c| {
                let (dx, dy) = (x - f64::from(c[0]), cy - f64::from(c[1]));
                (c[0] - cx).abs() < 1.0 && (0.0..1.0).contains(&dx) && (0.0..1.0).contains(&dy)
            })
        })
    }

    // ---- one frame ------------------------------------------------------------

    fn relayout(&mut self, window: Vec2, ppp: f64) {
        // Rounded, so dragging the window's edge does not reshuffle constantly.
        let aspect = f64::from(window.x / (window.y - 156.0 * ppp as f32).max(100.0)).clamp(0.3, 4.0);
        let shape = (aspect.ln() * 8.0).round() as i32;
        let want = (self.lib.revision, self.order, self.query.trim().to_string(), shape);
        let Some(made) = &self.made else {
            if self.lib.photos.is_empty() {
                return;
            }
            return self.rearrange(want, aspect, ppp);
        };
        if *made == want {
            return;
        }
        let asked = (made.1, &made.2, made.3) != (want.1, &want.2, want.3);
        let pace = if self.layout.sequence.is_empty() { 0.15 } else { 1.6 };
        let close = !self.was_home && (self.lib.left() > 0 || self.lib.scanning);
        if asked || (self.now - self.made_at > pace && !close) {
            self.rearrange(want, aspect, ppp);
        }
    }

    fn rearrange(&mut self, want: (u64, Order, String, i32), aspect: f64, ppp: f64) {
        let searched = self.made.as_ref().is_some_and(|m| m.2 != want.2);
        let t = Instant::now();
        let ids = arrange::matching(&self.lib.photos, &want.2);
        let found = t.elapsed();
        let next = arrange::arrange(&self.lib.photos, ids, want.1, aspect as f32);
        if self.log {
            eprintln!("search {found:.1?}, layout {:.1?}", t.elapsed() - found);
        }
        let first = self.layout.sequence.is_empty();
        let same = self.layout.cells == next.cells;
        // Hold on to the photo in the middle, if we are close to one.
        let anchor = (!self.was_home).then(|| self.focus.or_else(|| self.nearest())).flatten();
        let old = anchor.and_then(|a| self.layout.cells.get(a as usize).copied().flatten());
        self.layout = next;
        self.made = Some(want);
        self.made_at = self.now;
        if !same || self.flock.0.len() != self.lib.photos.len() {
            let t = (self.now - self.set_off) as f32;
            self.flock.send(t, &self.layout.cells, self.lib.photos.iter().map(|p| p.aspect()), self.layout.w, false);
            self.set_off = self.now;
        } else {
            // Nobody moves, but a photo may have learned its true shape.
            for (b, p) in self.flock.0.iter_mut().zip(&self.lib.photos) {
                b.aspect = p.aspect();
            }
        }
        self.wall.set_birds(&self.flock.0);
        let new = anchor.and_then(|a| self.layout.cells[a as usize]);
        match (anchor, old, new) {
            (Some(_), Some(o), Some(n)) if !searched => {
                if o != n {
                    let mut v = self.cam.view;
                    v.x += f64::from(n[0] - o[0]);
                    v.y += f64::from(n[1] - o[1]);
                    self.before = None;
                    self.cam.fly(v);
                }
            }
            _ if first => {
                let h = self.home(ppp);
                self.cam.jump(View { scale: h.scale * 1.25, ..h });
                self.cam.fly(h);
            }
            _ => self.go_home(ppp),
        }
    }

    fn nearest(&self) -> Option<u32> {
        let d = |id: &u32| self.layout.cells[*id as usize].map_or(f64::MAX, |c| (f64::from(c[0]) + 0.5 - self.cam.view.x).hypot(f64::from(c[1]) + 0.5 - self.cam.view.y));
        self.layout.sequence.iter().copied().min_by(|a, b| d(a).total_cmp(&d(b)))
    }

    fn keys(&mut self, ctx: &egui::Context, ppp: f64) {
        let mut acts = Vec::new();
        let (mut copy, mut star, mut esc, mut home, mut enter, mut full) = (false, false, false, false, false, false);
        ctx.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Copy => copy = true,
                    egui::Event::Key { key, pressed: true, modifiers, repeat, .. } => match key {
                        Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown if !modifiers.any() => acts.push(*key),
                        Key::Escape => esc = true,
                        Key::Home => home = true,
                        Key::Enter if !repeat => enter = true,
                        Key::D if modifiers.command => star = true,
                        Key::F11 => full = true,
                        Key::F1 => self.help = !self.help,
                        Key::F5 => self.lib.rescan(),
                        _ => {}
                    },
                    _ => {}
                }
            }
        });
        if full {
            let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!on));
        }
        if std::mem::take(&mut self.tab) {
            let i = Order::ALL.iter().position(|o| *o == self.order).unwrap_or(0);
            self.set_order(Order::ALL[(i + 1) % 4]);
        }
        for k in acts {
            if self.focus.is_some() {
                self.step_photo(k, ppp);
            } else {
                let (dx, dy) = match k {
                    Key::ArrowLeft => (1.0, 0.0),
                    Key::ArrowRight => (-1.0, 0.0),
                    Key::ArrowUp => (0.0, 1.0),
                    _ => (0.0, -1.0),
                };
                self.cam.throw(dx * 1400.0 * ppp, dy * 1400.0 * ppp);
            }
        }
        if home {
            self.go_home(ppp);
        }
        if esc {
            if self.help {
                self.help = false;
            } else if self.focus.is_some() || !self.was_home {
                self.back(ppp);
            } else if !self.query.is_empty() {
                self.query.clear();
            } else {
                self.go_home(ppp);
            }
        }
        match self.focus {
            Some(id) => {
                let path = self.lib.photos[id as usize].path.clone();
                if copy {
                    self.copy(path.clone());
                }
                if star {
                    self.lib.toggle_star(id);
                }
                if enter {
                    system::open(&path);
                }
            }
            // Enter after a search lands on the first hit.
            None if enter => {
                if let Some(id) = self.layout.sequence.first().copied() {
                    self.visit(id, ppp);
                }
            }
            None => {}
        }
    }

    fn copy(&mut self, path: PathBuf) {
        system::copy_image(path);
        self.say("Copied the picture");
    }

    fn say(&mut self, s: impl Into<String>) {
        self.note = Some((s.into(), self.now));
    }

    fn back(&mut self, ppp: f64) {
        match self.before.take() {
            Some(v) => {
                self.bound_for = None;
                self.cam.fly(v);
            }
            None => self.go_home(ppp),
        }
    }

    fn pointer(&mut self, ui: &egui::Ui, area: Rect, r: &egui::Response, dt: f64, ppp: f64) {
        let px = |p: Pos2| (f64::from(p.x - area.min.x) * ppp, f64::from(p.y - area.min.y) * ppp);
        let mut zoom = 1.0f64;
        ui.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::MouseWheel { unit, delta, .. } => {
                        zoom *= match unit {
                            egui::MouseWheelUnit::Point => (f64::from(delta.y) / 160.0).exp(),
                            egui::MouseWheelUnit::Line => 1.32f64.powf(f64::from(delta.y)),
                            egui::MouseWheelUnit::Page => 2f64.powf(f64::from(delta.y)),
                        }
                    }
                    egui::Event::Zoom(z) => zoom *= f64::from(*z),
                    _ => {}
                }
            }
        });
        let over = r.hover_pos();
        if zoom != 1.0
            && let Some(p) = over
        {
            let (x, y) = px(p);
            self.bound_for = None;
            self.cam.zoom_at(zoom, x, y);
        }
        if r.dragged() {
            let d = r.drag_delta();
            self.bound_for = None;
            self.cam.drag(f64::from(d.x) * ppp, f64::from(d.y) * ppp);
            self.drag.push((self.now, d));
            self.drag.retain(|s| self.now - s.0 < 0.09);
        } else if r.drag_stopped() {
            let sum = self.drag.iter().filter(|s| self.now - s.0 < 0.09).fold(Vec2::ZERO, |a, s| a + s.1);
            self.cam.throw(f64::from(sum.x) * ppp / 0.09, f64::from(sum.y) * ppp / 0.09);
            self.drag.clear();
        }
        self.cam.step(dt);
        self.cam.keep_near(f64::from(self.layout.w), f64::from(self.layout.h));

        self.hover = over.filter(|_| !r.dragged()).and_then(|p| {
            let (x, y) = px(p);
            let (wx, wy) = self.cam.to_wall(x, y);
            self.photo_at(wx, wy)
        });
        if r.clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            let (x, y) = px(p);
            let (wx, wy) = self.cam.to_wall(x, y);
            match self.photo_at(wx, wy) {
                Some(id) if self.focus == Some(id) => {
                    // A second click goes back; after zooming in, it re-centres.
                    let fit = self.photo_view(id, ppp).map_or(1.0, |v| v.scale);
                    if self.cam.view.scale > fit * 1.15 { self.visit(id, ppp) } else { self.back(ppp) }
                }
                Some(id) => self.visit(id, ppp),
                None if self.focus.is_some() => self.back(ppp),
                None => {}
            }
        }
    }

    /// Asks for the pictures this view needs, nearest the middle first.
    fn stream(&mut self) {
        let (w, h) = self.cam.window;
        let s = self.cam.view.scale;
        self.wall.begin();
        // Uploading is spread over frames, so arrivals never cause a stutter.
        let t = Instant::now();
        let budget = Duration::from_millis(if self.tour.is_some() { 1000 } else { 4 });
        for (st, max) in [(&self.views, 1), (&self.tiles, 400)] {
            let mut n = 0;
            while n < max
                && t.elapsed() < budget
                && let Some(l) = st.take()
            {
                n += 1;
                if let Some(m) = &l.mips {
                    self.wall.accept(l.id, l.what, m, self.now as f32);
                }
            }
        }
        let view_from = wall::VIEW_FROM.max((w * h / 22.0).sqrt());
        let (mut tiles, mut views, mut hurry) = (Vec::new(), Vec::new(), Vec::new());
        let ask = |wall: &mut Wall, id: u32, what: What, d: f64, list: &mut Vec<(f64, Want)>| {
            if !wall.touch(id, what) {
                let p = &self.lib.photos[id as usize];
                let path = if matches!(what, What::View | What::Full) { p.path.clone() } else { PathBuf::new() };
                list.push((d, Want { id, what, thumbs: p.thumbs, path }));
            }
        };
        let waiting = self.lib.left() > 0;
        if s >= wall::SMALL_FROM || waiting {
            for id in &self.layout.sequence {
                let Some(c) = self.layout.cells[*id as usize] else { continue };
                let (x, y) = self.cam.to_screen(f64::from(c[0]) + 0.5, f64::from(c[1]) + 0.5);
                if x < -s || y < -s || x > w + s || y > h + s {
                    continue;
                }
                let d = (x - w / 2.0).hypot(y - h / 2.0);
                if self.lib.photos[*id as usize].state != State::Ready {
                    hurry.push((d, *id));
                    continue;
                }
                if s >= wall::SMALL_FROM {
                    ask(&mut self.wall, *id, What::Small, d, &mut tiles);
                }
                if s >= wall::LARGE_FROM {
                    ask(&mut self.wall, *id, What::Large, d, &mut tiles);
                }
                if s >= view_from {
                    ask(&mut self.wall, *id, What::View, d, &mut views);
                }
            }
        }
        // The photo we are flying to, then its neighbours in case of an arrow key.
        let mut soon = Vec::new();
        if let Some(id) = self.bound_for.or(self.focus) {
            soon.push((-2.0, id));
            if !self.cam.flying()
                && let Some(i) = self.layout.sequence.iter().position(|x| *x == id)
            {
                soon.extend([i.checked_sub(1), Some(i + 1)].into_iter().flatten().filter_map(|i| self.layout.sequence.get(i)).map(|n| (1e6, *n)));
            }
        }
        for (d, id) in soon {
            if self.lib.photos[id as usize].state == State::Ready {
                ask(&mut self.wall, id, What::View, d, &mut views);
            }
        }
        if let Some(id) = self.focus {
            let p = &self.lib.photos[id as usize];
            let long = p.size.0.max(p.size.1);
            if p.state == State::Ready && s > f64::from(stream::VIEW_SIDE) * 1.15 && long > stream::VIEW_SIDE * 5 / 4 {
                ask(&mut self.wall, id, What::Full, -1.0, &mut views);
            }
        }
        for (list, st) in [(&mut tiles, &self.tiles), (&mut views, &self.views)] {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
            // One photo can be asked for twice, as visible and as next.
            let mut seen = std::collections::HashSet::new();
            st.want(list.drain(..).map(|l| l.1).filter(|w| seen.insert((w.id, w.what))).collect());
        }
        if waiting {
            hurry.sort_by(|a, b| b.0.total_cmp(&a.0));
            self.lib.hurry(hurry.into_iter().rev().take(400).rev().map(|h| h.1).collect());
        }
    }

    fn act(&mut self, a: Act, ctx: &egui::Context, ppp: f64) {
        match a {
            Act::Order(o) => self.order = o,
            Act::Search(q) => self.query = q,
            Act::Photo(n) => {
                if let Some(id) = self.layout.sequence.get(n).copied() {
                    self.visit(id, ppp);
                }
            }
            Act::Zoom(k) => {
                let v = self.cam.view;
                self.cam.fly(View { scale: v.scale * k, ..v });
            }
            Act::Next => self.step_photo(Key::ArrowRight, ppp),
            Act::Home => self.go_home(ppp),
            Act::End => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let area = ui.max_rect();
        let ppp = f64::from(ctx.pixels_per_point());
        self.cam.window = (f64::from(area.width()) * ppp, f64::from(area.height()) * ppp);

        // Time
        let real = self.last.elapsed().as_secs_f64().min(0.05);
        self.last = Instant::now();
        let mut dt = real;
        if self.tour.is_some() {
            dt = self.tour_step(&ctx, ppp);
        }
        self.now += dt;

        // News from the background
        for id in self.lib.poll() {
            self.wall.tiny_changed(id);
            self.wall.forget(id);
        }
        if let Some(t) = self.lib.trouble.take() {
            self.say(t);
        }
        let first = !self.seen_photos && !self.lib.photos.is_empty();
        if first {
            self.seen_photos = true;
            for id in 0..self.lib.photos.len() as u32 {
                self.wall.tiny_changed(id);
            }
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped {
            // Dropping a photo means its folder.
            let dir = if p.is_dir() { Some(p) } else { p.parent().map(Path::to_path_buf) };
            if let Some(d) = dir {
                self.add_folder(d);
            }
        }
        let rolling = self.lib.photos.len();
        self.relayout(vec2(self.cam.window.0 as f32, self.cam.window.1 as f32), ppp);
        let more_tinies = self.wall.upload_tinies(&self.lib.tinies, if first || self.tour.is_some() { 4000 } else { 24 });
        if first && self.log {
            eprintln!("{} photos on the wall {:?} after start", rolling, self.started.elapsed());
        }

        // Hands
        let r = ui.interact(area, ui.scope_id().with("wall"), egui::Sense::click_and_drag());
        self.keys(&ctx, ppp);
        self.pointer(ui, area, &r, dt, ppp);
        let home = self.home(ppp);
        self.cam.limits = (home.scale * 0.6, (home.scale * 2.0).max(self.cam.window.0.max(self.cam.window.1) * 12.0));
        self.was_home = self.cam.target_scale() < home.scale * 1.6;

        // What is in front of us
        let s = self.cam.view.scale;
        let near = s / self.cam.window.0.min(self.cam.window.1);
        let uncrop = smooth(0.26, 0.55, near);
        let close = smooth(0.42, 0.78, near);
        self.focus = if near > 0.5 { self.photo_at(self.cam.view.x, self.cam.view.y).or(self.focus.filter(|f| self.layout.cells.get(*f as usize).is_some_and(Option::is_some))) } else { None };
        if !self.cam.flying() && self.bound_for.is_some() && self.bound_for != self.focus {
            self.bound_for = None;
        }
        self.stream();

        let anim = (self.now - self.set_off) as f32;
        let gliding = anim < wall::SECONDS + wall::MAX_DELAY;
        let g = Globals {
            center: [self.cam.view.x as f32, self.cam.view.y as f32],
            window: [self.cam.window.0 as f32, self.cam.window.1 as f32],
            scale: s as f32,
            now: self.now as f32,
            anim,
            uncrop: uncrop as f32,
            focus: close as f32,
            focus_id: self.bound_for.or(self.focus).map_or(-1.0, |f| f as f32),
            hover_id: self.hover.filter(|_| !gliding).map_or(-1.0, |f| f as f32),
            ..Default::default()
        };
        let sharp: Vec<u32> = if s > wall::LARGE_FROM {
            let (x0, y0) = self.cam.to_wall(0.0, 0.0);
            let (x1, y1) = self.cam.to_wall(self.cam.window.0, self.cam.window.1);
            let seen = |id: &u32| gliding || self.layout.cells[*id as usize].is_some_and(|c| f64::from(c[0]) + 1.0 > x0 && f64::from(c[1]) + 1.0 > y0 && f64::from(c[0]) < x1 && f64::from(c[1]) < y1);
            let mut v: Vec<u32> = self.layout.sequence.iter().copied().filter(seen).collect();
            v.sort_by_key(|id| Some(*id) == self.focus);
            v
        } else {
            Vec::new()
        };
        let scene = self.wall.scene(g, sharp.into_iter());
        ui.painter().rect_filled(area, 0.0, WALL);
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(area, scene));

        // Words
        let settled = smooth(0.5, 1.1, f64::from(anim)) as f32;
        self.titles(ui, area, ppp, settled * (1.0 - close as f32));
        if self.lib.roots.is_empty() {
            self.welcome(ui, area);
        } else {
            self.controls(ui, area, ppp, close as f32);
        }
        if self.help {
            self.help_card(&ctx);
        }
        self.toast(ui, area);

        // Asked for after this frame was laid out, so it needs another one.
        let asked = self.made.as_ref().is_some_and(|m| m.1 != self.order || m.2 != self.query.trim());
        // Sleep when nothing moves: an idle wall costs nothing.
        if asked || self.cam.moving() || gliding || more_tinies || self.tour.is_some() {
            ctx.request_repaint();
        } else if !self.views.idle() || !self.tiles.idle() || self.now - self.made_at < 2.0 {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.lib.left() > 0 || self.lib.scanning || self.note.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.log {
            self.costs.push(self.last.elapsed().as_secs_f64() * 1000.0);
            if self.costs.len() == 100 {
                self.costs.sort_by(f64::total_cmp);
                eprintln!("work per frame: median {:.1} ms, worst {:.1} ms (scale {s:.1})", self.costs[50], self.costs[99]);
                self.costs.clear();
            }
        }
    }

    /// Advances a tour by one saved frame, or holds time still until the
    /// current frame is complete. Returns how far the clock moves.
    fn tour_step(&mut self, ctx: &egui::Context, ppp: f64) -> f64 {
        let still = self.now - self.set_off > f64::from(wall::SECONDS + wall::MAX_DELAY);
        let ready = !self.lib.scanning && self.lib.left() == 0 && self.views.idle() && self.tiles.idle() && self.made.as_ref().is_some_and(|m| m.0 == self.lib.revision);
        let Some(t) = &mut self.tour else { return 0.0 };
        let shot = t.shot.lock().unwrap().take();
        if let Some(img) = shot {
            if let Err(e) = t.save(&img) {
                eprintln!("wallfly: {e}");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            (t.waiting, t.calm) = (false, 0);
            t.time += 1.0 / FPS;
            let mut acts = Vec::new();
            while let Some(a) = t.due() {
                acts.push(a);
            }
            for a in acts {
                self.act(a, ctx, ppp);
            }
            return 1.0 / FPS;
        }
        if !t.waiting {
            // Two quiet frames in a row: the wish list was filled and drained.
            t.calm = if ready && (still || t.time > 0.0) { t.calm + 1 } else { 0 };
            if t.calm >= 3 {
                t.waiting = true;
                let (slot, c) = (t.shot.clone(), ctx.clone());
                let done = egui::ScreenshotCallback::new(move |img| {
                    *slot.lock().unwrap() = Some(img);
                    c.request_repaint();
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(done));
            }
        }
        // Before the first picture is ready, let the layout keep its own pace.
        if t.time > 0.0 || (ready && still) { 0.0 } else { 1.0 / FPS }
    }

    // ---- words and controls ---------------------------------------------------

    fn titles(&self, ui: &egui::Ui, area: Rect, ppp: f64, alpha: f32) {
        if alpha < 0.02 {
            return;
        }
        let p = ui.painter();
        let mut right = std::collections::HashMap::<i32, f32>::new();
        for (i, s) in self.layout.sections.iter().enumerate() {
            let (x, y) = self.cam.to_screen(f64::from(s.x), f64::from(s.y));
            let w = (f64::from(s.w) * self.cam.view.scale / ppp) as f32;
            let at = area.min + vec2((x / ppp) as f32, (y / ppp) as f32);
            if at.x > area.max.x || at.x + w < area.min.x || at.y < area.min.y - 4.0 || at.y > area.max.y + 40.0 {
                continue;
            }
            let rows = (s.h as f64).max(1.0);
            let head = ((rows * 0.13).max(f64::from(arrange::HEAD_MIN)) * self.cam.view.scale / ppp) as f32;
            let size = (head * 0.62).clamp(11.0, 26.0).round();
            if head < 10.0 {
                continue;
            }
            let title = p.layout_no_wrap(s.title.clone(), semi(size), INK.gamma_multiply(alpha));
            // A name wider than its block waits until we are closer.
            let free = right.get(&(s.y as i32)).is_none_or(|r| at.x > *r + 6.0);
            let next = self.layout.sections.get(i + 1).filter(|n| n.y == s.y);
            let room = next.map_or(f32::INFINITY, |n| (f64::from(n.x - s.x) * self.cam.view.scale / ppp) as f32 - 6.0);
            if !free || title.size().x > room {
                continue;
            }
            let base = at.y - 5.0 - head * 0.06;
            let count = p.layout_no_wrap(thousands(s.count), body((size * 0.68).max(10.0)), DIM.gamma_multiply(alpha));
            let tw = title.size().x;
            p.galley(pos2(at.x + 1.0, base - title.size().y), title, INK);
            let mut end = at.x + tw;
            if tw + count.size().x + 8.0 < w {
                end += 8.0 + count.size().x;
                p.galley(pos2(at.x + tw + 8.0, base - count.size().y - size * 0.08), count, DIM);
            }
            right.insert(s.y as i32, end);
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, area: Rect, ppp: f64, close: f32) {
        let ctx = ui.ctx().clone();
        let shown = self.layout.sequence.len();
        let total = self.lib.photos.iter().filter(|p| p.state != State::Gone).count();

        // Where am I: top left
        let place = self.whereabouts(shown, total);
        if close < 0.98 {
            let g = ui.painter().layout_no_wrap(place, body(13.5), INK);
            let r = Rect::from_min_size(area.min + vec2(28.0, 34.0 - g.size().y / 2.0), g.size());
            if !self.was_home {
                ui.painter().rect_filled(r.expand2(vec2(12.0, 9.0)), 17.0, GLASS);
            }
            ui.painter().galley(r.min, g, INK);
        }

        // Search: top middle. Always listening, so typing anywhere searches.
        let wide = 330.0f32.min(area.width() - 360.0).max(150.0);
        egui::Area::new(egui::Id::unique("search")).anchor(Align2::CENTER_TOP, vec2(0.0, 16.0)).show(&ctx, |ui| {
            glass().inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
                ui.set_width(wide);
                let hint = egui::RichText::new("Type to search: march 2023 istanbul").color(DIM).font(body(14.0));
                let e = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(hint).frame(egui::Frame::NONE).font(body(14.0)).text_color(INK).desired_width(wide));
                if self.tour.is_none() && ctx.memory(|m| m.focused()).is_none() {
                    e.request_focus();
                }
            });
        });

        // Folder and help: top right
        egui::Area::new(egui::Id::unique("corner")).anchor(Align2::RIGHT_TOP, vec2(-20.0, 16.0)).show(&ctx, |ui| {
            glass().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.menu_button(egui::RichText::new("Folders").font(body(13.0)), |ui| self.folder_menu(ui));
                    if ui.button(egui::RichText::new("?").font(semi(13.0))).on_hover_text("Keys and tips (F1)").clicked() {
                        self.help = !self.help;
                    }
                });
            });
        });

        // Order: bottom middle, giving way to the photo's own story up close.
        if close < 0.5 {
            egui::Area::new(egui::Id::unique("order")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -20.0)).show(&ctx, |ui| {
                glass().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for o in Order::ALL {
                            let on = o == self.order;
                            let text = egui::RichText::new(o.label()).font(if on { semi(14.0) } else { body(14.0) }).color(if on { Color32::BLACK } else { INK });
                            let b = egui::Button::new(text).fill(if on { ACCENT } else { Color32::TRANSPARENT }).min_size(vec2(74.0, 30.0));
                            if ui.add(b).on_hover_text("Tab goes to the next one").clicked() {
                                self.set_order(o);
                            }
                        }
                    });
                });
            });
        } else if let Some(id) = self.focus {
            let fit = self.photo_view(id, ppp).map_or(1.0, |v| v.scale);
            if self.cam.view.scale < fit * 1.35 {
                self.caption(&ctx, id);
            }
        }

        // Progress: bottom left
        let left = self.lib.left();
        let news = if left > 0 {
            format!("Reading photos, {} to go", thousands(left))
        } else if self.lib.scanning && total == 0 {
            "Looking for photos".into()
        } else {
            String::new()
        };
        if !news.is_empty() && close < 0.5 {
            let at = area.left_bottom() + vec2(28.0, -36.0);
            let t = ui.painter().text(at, Align2::LEFT_CENTER, news, body(12.5), DIM);
            let k = 1.0 - left as f32 / total.max(1) as f32;
            let bar = Rect::from_min_size(t.left_bottom() + vec2(0.0, 5.0), vec2(150.0, 2.0));
            ui.painter().rect_filled(bar, 1.0, Color32::from_white_alpha(28));
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(150.0 * k.clamp(0.0, 1.0), 2.0)), 1.0, ACCENT);
        }

        // Nothing to show: say why
        if shown == 0 && !self.lib.scanning && left == 0 {
            let (a, b) = if total == 0 {
                ("No photos in this folder", "Wallfly shows JPEG, HEIC, PNG, WebP, TIFF, GIF and BMP files.")
            } else {
                ("Nothing matches", "Try a year, a month, a place, a color or part of a file name. Esc clears the search.")
            };
            ui.painter().text(area.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, a, semi(24.0), INK);
            ui.painter().text(area.center() + vec2(0.0, 18.0), Align2::CENTER_CENTER, b, body(14.0), DIM);
        }
    }

    fn whereabouts(&self, shown: usize, total: usize) -> String {
        if !self.was_home
            && let Some(id) = self.hover.or_else(|| self.nearest())
        {
            let p = &self.lib.photos[id as usize];
            let (y, m, _) = dates::civil(p.taken);
            let when = format!("{} {y}", dates::MONTHS[m as usize - 1]);
            return match self.order {
                Order::Place if !p.country.is_empty() => p.place(),
                Order::Folder => p.folder(),
                _ => when,
            };
        }
        let s = if total == 1 { "" } else { "s" };
        if shown == total { format!("{} photo{s}", thousands(total)) } else { format!("{} of {} photo{s}", thousands(shown), thousands(total)) }
    }

    fn caption(&mut self, ctx: &egui::Context, id: u32) {
        let p = &self.lib.photos[id as usize];
        let title = if p.dated { dates::pretty(p.taken) } else { p.name() };
        let mut facts: Vec<String> = Vec::new();
        facts.extend([p.place(), p.camera.clone()].into_iter().filter(|s| !s.is_empty()));
        if p.size.0 > 0 {
            facts.push(format!("{} × {}", p.size.0, p.size.1));
        }
        if p.dated {
            facts.push(p.name());
        }
        let (path, star) = (p.path.clone(), p.star);
        egui::Area::new(egui::Id::unique("caption")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -20.0)).show(ctx, |ui| {
            glass().inner_margin(egui::Margin { left: 18, right: 10, top: 9, bottom: 9 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(egui::RichText::new(title).font(semi(15.0)).color(INK));
                        ui.label(egui::RichText::new(facts.join("   ")).font(body(12.5)).color(DIM));
                    });
                    ui.add_space(14.0);
                    let mut b = |t: &str, tip: &str, c: Color32| ui.button(egui::RichText::new(t).font(body(13.0)).color(c)).on_hover_text(tip).clicked();
                    if b(if star { "Starred" } else { "Star" }, "Ctrl D. Search \"starred\" to see them all", if star { ACCENT } else { INK }) {
                        self.lib.toggle_star(id);
                    }
                    if b("Copy", "Ctrl C", INK) {
                        self.copy(path.clone());
                    }
                    if b("Show file", "In its folder", INK) {
                        system::reveal(&path);
                    }
                    if b("Open", "Enter. In your usual photo app", INK) {
                        system::open(&path);
                    }
                });
            });
        });
    }

    fn folder_menu(&mut self, ui: &mut egui::Ui) {
        let mut drop = None;
        for (i, r) in self.lib.roots.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(r.display().to_string()).color(DIM).font(body(12.5)));
                if self.lib.roots.len() > 1 && ui.small_button("Hide").on_hover_text("Takes these photos off the wall. The files stay where they are").clicked() {
                    drop = Some(i);
                }
            });
        }
        if let Some(i) = drop {
            let mut r = self.lib.roots.clone();
            r.remove(i);
            self.set_folders(r);
        }
        if self.lib.in_cloud > 0 {
            let t = format!("{} photos are only in the cloud, so they are not shown", thousands(self.lib.in_cloud));
            ui.label(egui::RichText::new(t).color(DIM).font(body(12.5)));
        }
        ui.separator();
        if ui.button("Add a folder…").clicked() {
            ui.close();
            self.pick_folder();
        }
        if ui.button("Look for changes").on_hover_text("F5").clicked() {
            ui.close();
            self.tiles.forgive();
            self.views.forgive();
            self.lib.rescan();
        }
    }

    fn welcome(&mut self, ui: &mut egui::Ui, area: Rect) {
        let c = area.center();
        // A quiet field of tiles behind the words.
        let hues = [0xe76f51, 0xf4a261, 0xe9c46a, 0x8ab17d, 0x2a9d8f, 0x287271, 0x4a6fa5, 0x6d5a9c, 0xb56576];
        let side = 30.0;
        let (nx, ny) = ((area.width() / side) as i32 + 1, (area.height() / side) as i32 + 1);
        for y in 0..ny {
            for x in 0..nx {
                let at = area.min + vec2(x as f32 + 0.5, y as f32 + 0.5) * side;
                let d = ((at.x - c.x) / area.width() * 2.0).hypot((at.y - c.y) / area.height() * 2.0);
                let n = ((x * 7919 + y * 104_729) as u32).wrapping_mul(2_654_435_769) >> 24;
                let h: u32 = hues[((x as f32 / nx as f32 * 8.0) + n as f32 / 256.0) as usize % 9];
                let a = ((d - 0.45).clamp(0.0, 0.6) * 0.9) * (0.5 + n as f32 / 512.0);
                let col = Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8).gamma_multiply(a);
                ui.painter().rect_filled(Rect::from_center_size(at, Vec2::splat(side - 3.0)), 3.0, col);
            }
        }
        let p = ui.painter();
        p.text(c - vec2(0.0, 84.0), Align2::CENTER_CENTER, "Every photo you own, on one wall", semi(34.0), INK);
        p.text(c - vec2(0.0, 40.0), Align2::CENTER_CENTER, "Drop a folder here, or pick one to start.", body(16.0), DIM);
        p.text(c + vec2(0.0, 78.0), Align2::CENTER_CENTER, "Wallfly only looks. It never moves, changes or uploads a photo.", body(13.0), DIM);
        let mut go = None;
        egui::Area::new(egui::Id::unique("welcome")).fixed_pos(c + vec2(0.0, 18.0)).pivot(Align2::CENTER_CENTER).show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let pics = dirs::picture_dir().filter(|d| d.is_dir());
                let main = egui::Button::new(egui::RichText::new("Choose a folder").font(semi(15.0)).color(Color32::BLACK)).fill(ACCENT).min_size(vec2(160.0, 40.0));
                if ui.add(main).clicked() {
                    go = Some(None);
                }
                if let Some(d) = pics {
                    let b = egui::Button::new(egui::RichText::new("Use my Pictures folder").font(body(15.0)).color(INK)).fill(GLASS).min_size(vec2(190.0, 40.0));
                    if ui.add(b).clicked() {
                        go = Some(Some(d));
                    }
                }
            });
        });
        match go {
            Some(Some(d)) => self.add_folder(d),
            Some(None) => self.pick_folder(),
            None => {}
        }
    }

    fn help_card(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("help")).order(egui::Order::Foreground).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
            glass().fill(Color32::from_rgb(24, 24, 27)).inner_margin(28).show(ui, |ui| {
                ui.label(egui::RichText::new("Getting around").font(semi(20.0)).color(INK));
                ui.add_space(10.0);
                egui::Grid::new("keys").num_columns(2).spacing(vec2(28.0, 9.0)).show(ui, |ui| {
                    for (k, v) in [
                        ("Scroll or pinch", "Fly in and out"),
                        ("Drag", "Move the wall"),
                        ("Click a photo", "Fly to it. Click again to go back"),
                        ("Just type", "Search dates, places, cameras, colors, names"),
                        ("Tab", "Next order: time, color, place, folder"),
                        ("Arrow keys", "Next photo"),
                        ("Enter", "Open in your usual photo app"),
                        ("Ctrl C,  Ctrl D", "Copy the picture,  star it"),
                        ("Esc,  Home", "Step back,  see everything"),
                        ("F5,  F11", "Look for new photos,  full screen"),
                    ] {
                        ui.label(egui::RichText::new(k).font(semi(13.5)).color(ACCENT));
                        ui.label(egui::RichText::new(v).font(body(13.5)).color(INK));
                        ui.end_row();
                    }
                });
                ui.add_space(12.0);
                ui.label(egui::RichText::new("Place names: GeoNames, CC BY 4.0").font(body(11.0)).color(DIM));
            });
        });
        if ctx.input(|i| i.pointer.any_click()) && self.now > 0.0 && !ctx.input(|i| i.pointer.latest_pos().is_some_and(|p| p.y < 60.0)) {
            self.help = false;
        }
    }

    fn toast(&mut self, ui: &egui::Ui, area: Rect) {
        let Some((text, at)) = &self.note else { return };
        let age = self.now - at;
        if age > 2.0 {
            self.note = None;
            return;
        }
        let a = (smooth(0.0, 0.15, age) * (1.0 - smooth(1.6, 2.0, age))) as f32;
        let g = ui.painter().layout_no_wrap(text.clone(), body(14.0), INK.gamma_multiply(a));
        let r = Rect::from_center_size(pos2(area.center().x, area.top() + 86.0), g.size() + vec2(32.0, 18.0));
        ui.painter().rect_filled(r, r.height() / 2.0, GLASS.gamma_multiply(a));
        ui.painter().galley(r.min + vec2(16.0, 9.0), g, INK);
    }
}

fn glass() -> egui::Frame {
    egui::Frame::NONE.fill(GLASS).corner_radius(22).stroke(Stroke::new(1.0, Color32::from_white_alpha(20))).inner_margin(egui::Margin::symmetric(6, 5))
}

fn style(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    for (name, data) in [("inter", &include_bytes!("../assets/fonts/Inter-Regular.ttf")[..]), ("inter-semi", &include_bytes!("../assets/fonts/Inter-SemiBold.ttf")[..])] {
        f.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_static(data)));
    }
    let rest = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str| std::iter::once(first.to_string()).chain(rest.iter().cloned()).collect::<Vec<_>>();
    f.families.insert(FontFamily::Proportional, with("inter"));
    f.families.insert(FontFamily::Name("semi".into()), with("inter-semi"));
    ctx.set_fonts(f);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = WALL;
        v.window_fill = Color32::from_rgb(24, 24, 27);
        v.text_cursor.blink = false;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(16);
            w.bg_stroke = Stroke::NONE;
            w.expansion = 0.0;
        }
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(22);
        v.widgets.active.weak_bg_fill = Color32::from_white_alpha(36);
        v.widgets.open.weak_bg_fill = Color32::from_white_alpha(22);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.interaction.selectable_labels = false;
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }

    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        // Tab means "next order" here, so egui must not see it. Holding it
        // down counts once: the repeats arrive as more presses.
        self.tab_down &= raw.focused;
        raw.events.retain(|e| match e {
            egui::Event::Key { key: Key::Tab, pressed, modifiers, .. } => {
                self.tab |= *pressed && !self.tab_down && *modifiers == Modifiers::NONE;
                self.tab_down = *pressed;
                false
            }
            _ => true,
        });
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        WALL.to_normalized_gamma_f32()
    }
}

/// Supported file types, for messages.
pub fn formats() -> String {
    decode::EXTENSIONS.join(", ")
}
