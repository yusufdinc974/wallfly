//! Times the work behind the README's numbers on your own computer:
//!
//!     cargo run --release --example measure -- FOLDER
use std::time::Instant;
use wallfly::{decode, library::Library, meta, stream};

fn main() {
    let dir = std::path::absolute(std::env::args().nth(1).expect("give a folder of photos")).expect("path");
    let tmp = std::env::temp_dir().join(format!("wallfly-measure-{}", std::process::id()));
    let run = |what: &str| {
        let t = Instant::now();
        let mut l = Library::open(&tmp, &tmp, None).expect("cache");
        l.set_roots(vec![dir.clone()]);
        let known = l.photos.len();
        let shown = t.elapsed();
        while l.scanning || l.left() > 0 {
            l.poll();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        l.poll();
        println!("{what}: {known} photos known after {shown:.1?}, all {} ready after {:.1?}", l.photos.len(), t.elapsed());
        l
    };
    let l = run("first start");
    let mut times: Vec<_> = l
        .photos
        .iter()
        .step_by((l.photos.len() / 40).max(1))
        .filter_map(|p| {
            let t = Instant::now();
            let b = std::fs::read(&p.path).ok()?;
            let d = decode::decode(&b, meta::read(&b).orientation, Some(stream::VIEW_SIDE)).ok()?;
            decode::mips(&d.img, 16);
            Some(t.elapsed())
        })
        .collect();
    times.sort();
    if let Some(m) = times.get(times.len() / 2) {
        println!("opening one photo sharp: {m:.1?} (median of {})", times.len());
    }
    drop(l);
    run("second start");
    let size: u64 = std::fs::read_dir(&tmp).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
    println!("cache: {:.1} MB", size as f64 / 1e6);
    let _ = std::fs::remove_dir_all(&tmp);
}
