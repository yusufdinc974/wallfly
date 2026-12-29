//! Plays a written tour and saves every frame, for making demo clips.
//!
//! ```text
//! wallfly --tour tour.txt frames.rgb [folder]
//! ```
//!
//! Each line of the tour is a time in seconds and what happens then:
//! `order color`, `search istanbul 2023`, `photo 1200`, `zoom 6`, `next`,
//! `home`, `end`. Frames are raw RGB at 30 a second, and `frames.size` says
//! how wide and tall they are. Time stands still until
//! every picture in view has loaded, so the clip shows the app at its best
//! speed, not the recording computer's.
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FPS: f64 = 30.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Order(crate::arrange::Order),
    Search(String),
    Photo(usize),
    Zoom(f64),
    Next,
    Home,
    End,
}

pub struct Tour {
    acts: std::collections::VecDeque<(f64, Act)>,
    out: std::io::BufWriter<std::fs::File>,
    /// Says how large the frames are: a small screen makes a smaller window.
    size: PathBuf,
    pub time: f64,
    /// Asked for a picture of the window, still waiting for it.
    pub waiting: bool,
    pub calm: u32,
    pub shot: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<egui::ColorImage>>>>,
}

pub fn parse(text: &str) -> Result<Vec<(f64, Act)>, String> {
    let mut out: Vec<(f64, Act)> = Vec::new();
    for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#')) {
        let bad = || format!("line {}: cannot understand \"{line}\"", n + 1);
        let mut w = line.trim().splitn(3, ' ');
        let at: f64 = w.next().and_then(|t| t.parse().ok()).ok_or_else(bad)?;
        let (verb, arg) = (w.next().ok_or_else(bad)?, w.next().unwrap_or(""));
        let act = match verb {
            "order" => Act::Order(crate::arrange::Order::ALL.into_iter().find(|o| o.label().eq_ignore_ascii_case(arg)).ok_or_else(bad)?),
            "search" => Act::Search(arg.to_string()),
            "photo" => Act::Photo(arg.parse().map_err(|_| bad())?),
            "zoom" => Act::Zoom(arg.parse().map_err(|_| bad())?),
            "next" => Act::Next,
            "home" => Act::Home,
            "end" => Act::End,
            _ => return Err(bad()),
        };
        if out.last().is_some_and(|l| l.0 > at) {
            return Err(format!("line {}: times must not go backwards", n + 1));
        }
        out.push((at, act));
    }
    Ok(out)
}

impl Tour {
    pub fn load(script: &Path, out: &PathBuf) -> Result<Self, String> {
        let text = std::fs::read_to_string(script).map_err(|e| format!("{}: {e}", script.display()))?;
        let f = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
        Ok(Self { acts: parse(&text)?.into(), out: std::io::BufWriter::new(f), size: out.with_extension("size"), time: 0.0, waiting: false, calm: 0, shot: Default::default() })
    }

    pub fn due(&mut self) -> Option<Act> {
        self.acts.pop_front_if(|a| a.0 <= self.time).map(|a| a.1)
    }

    pub fn save(&mut self, img: &egui::ColorImage) -> std::io::Result<()> {
        let rgb: Vec<u8> = img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
        self.out.write_all(&rgb)?;
        std::fs::write(&self.size, format!("{} {}", img.width(), img.height()))?;
        self.out.flush()
    }
}
