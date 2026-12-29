//! The whole path from a folder on disk to photos on the wall, and back
//! again after a restart.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use wallfly::cache::PackReader;
use wallfly::decode;
use wallfly::library::{Library, Photo, State};

struct Desk {
    _tmp: tempfile::TempDir,
    photos: PathBuf,
    cache: PathBuf,
    config: PathBuf,
}

fn desk() -> Desk {
    let t = tempfile::tempdir().unwrap();
    let d = |n: &str| t.path().join(n);
    let s = Desk { photos: d("photos"), cache: d("cache"), config: d("config"), _tmp: t };
    std::fs::create_dir_all(&s.photos).unwrap();
    s
}

fn picture(path: &Path, colour: [u8; 3], w: u16, h: u16) {
    // Grain keeps the file above the size of an icon.
    let px: Vec<u8> = (0..usize::from(w) * usize::from(h)).flat_map(|i| colour.map(|c| c.saturating_add((i.wrapping_mul(2_654_435_769) >> 20) as u8 % 24))).collect();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, 90).encode(&px, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
    std::fs::write(path, out).unwrap();
}

impl Desk {
    fn open(&self) -> Library {
        Library::open(&self.cache, &self.config, None).unwrap()
    }
    fn show(&self) -> Library {
        let mut l = self.open();
        l.set_roots(vec![self.photos.clone()]);
        settle(&mut l);
        l
    }
}

fn settle(l: &mut Library) {
    let t = Instant::now();
    loop {
        l.poll();
        if !l.scanning && l.left() == 0 {
            // `left` falls just after the message is sent, so all are in.
            l.poll();
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "never finished");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn shown(l: &Library) -> Vec<&Photo> {
    l.photos.iter().filter(|p| p.state != State::Gone).collect()
}

#[test]
fn a_folder_becomes_a_wall_and_survives_a_restart() {
    let d = desk();
    picture(&d.photos.join("a trip/IMG_20230514_180322.jpg"), [200, 30, 30], 640, 320);
    picture(&d.photos.join("b/ünïcode çay.jpg"), [30, 30, 200], 300, 500);
    std::fs::write(d.photos.join("notes.txt"), vec![b'x'; 9000]).unwrap();
    std::fs::write(d.photos.join("broken.jpg"), vec![7; 9000]).unwrap();
    picture(&d.photos.join(".hidden/secret.jpg"), [0, 200, 0], 300, 300);

    let l = d.show();
    let s = shown(&l);
    assert_eq!(s.len(), 2);
    let red = s.iter().find(|p| p.name().starts_with("IMG")).unwrap();
    assert_eq!((red.size, red.state, red.dated), ((640, 320), State::Ready, true));
    assert_eq!(decode::colour_name(red.colour), "red");
    assert!(red.words.contains(" may ") && red.words.contains(" 2023 ") && red.words.contains(" trip "));
    let tinies = l.tinies.clone();
    drop(l);

    // Second start: everything is there before the scan has said a word.
    let mut l = d.open();
    l.set_roots(vec![d.photos.clone()]);
    assert_eq!(shown(&l).len(), 2);
    settle(&mut l);
    let mut a: Vec<_> = tinies.chunks(decode::TINY_BYTES).filter(|t| t.iter().any(|b| *b != 26)).collect();
    let mut b: Vec<_> = l.tinies.chunks(decode::TINY_BYTES).filter(|t| t.iter().any(|b| *b != 26)).collect();
    a.sort();
    b.sort();
    assert_eq!(a, b);
    // And the thumbnails on disk are the right ones.
    let mut r = PackReader::open(&l.pack).unwrap();
    for p in shown(&l) {
        for (j, side) in [(r.small(p.thumbs).unwrap(), 64), (r.large(p.thumbs).unwrap(), 256)] {
            let i = decode::decode(&j, 1, None).unwrap().img;
            assert_eq!((i.w, i.h), (side, side));
            let t = decode::resize(&i, 16, 16).unwrap();
            assert_eq!(decode::colour_name(decode::main_colour(&t.px)), decode::colour_name(p.colour));
        }
    }
}

#[test]
fn changes_on_disk_are_noticed() {
    let d = desk();
    let (one, two, three) = (d.photos.join("1.jpg"), d.photos.join("2.jpg"), d.photos.join("3.jpg"));
    picture(&one, [200, 30, 30], 300, 300);
    picture(&two, [30, 160, 30], 300, 300);
    let mut l = d.show();
    assert_eq!(shown(&l).len(), 2);
    std::fs::remove_file(&two).unwrap();
    picture(&one, [30, 30, 210], 400, 300);
    picture(&three, [240, 220, 40], 300, 300);
    l.rescan();
    settle(&mut l);
    let s = shown(&l);
    assert_eq!(s.len(), 2);
    assert_eq!(decode::colour_name(s.iter().find(|p| p.path == one).unwrap().colour), "blue");
    drop(l);
    assert_eq!(shown(&d.show()).len(), 2);
}

#[test]
fn a_missing_drive_does_not_forget_its_photos() {
    let d = desk();
    picture(&d.photos.join("x/1.jpg"), [200, 30, 30], 300, 300);
    drop(d.show());
    let away = d.photos.with_file_name("unplugged");
    std::fs::rename(&d.photos, &away).unwrap();
    assert_eq!(shown(&d.show()).len(), 0);
    std::fs::rename(&away, &d.photos).unwrap();
    let mut l = d.open();
    l.set_roots(vec![d.photos.clone()]);
    assert_eq!(shown(&l).len(), 1, "back at once, without reading it again");
}

#[test]
fn a_torn_cache_loses_only_its_last_entry() {
    let d = desk();
    for i in 0..5 {
        picture(&d.photos.join(format!("{i}.jpg")), [40 * i, 90, 200], 300, 300);
    }
    drop(d.show());
    // As if the power went during the last write.
    let index = d.cache.join("index-v1");
    let b = std::fs::read(&index).unwrap();
    std::fs::write(&index, &b[..b.len() - 30]).unwrap();
    let mut l = d.open();
    l.set_roots(vec![d.photos.clone()]);
    assert_eq!(shown(&l).len(), 4);
    settle(&mut l);
    assert_eq!(shown(&l).len(), 5);
    drop(l);
    let l = d.show();
    assert!(shown(&l).iter().all(|p| p.state == State::Ready) && shown(&l).len() == 5);
}

#[test]
fn a_cache_of_garbage_is_rebuilt() {
    let d = desk();
    picture(&d.photos.join("1.jpg"), [200, 30, 30], 300, 300);
    std::fs::create_dir_all(&d.cache).unwrap();
    for f in ["index-v1", "thumbs-v1", "tiny-v1"] {
        std::fs::write(d.cache.join(f), (0..5000u32).map(|i| ((i * 7919) >> 3) as u8).collect::<Vec<_>>()).unwrap();
    }
    assert_eq!(shown(&d.show()).len(), 1);
    let l = d.show();
    let p = shown(&l)[0];
    let j = PackReader::open(&l.pack).unwrap().large(p.thumbs).unwrap();
    assert!(decode::decode(&j, 1, None).is_ok());
}

#[test]
fn stars_are_kept_and_searchable() {
    let d = desk();
    picture(&d.photos.join("1.jpg"), [200, 30, 30], 300, 300);
    picture(&d.photos.join("2.jpg"), [30, 30, 200], 300, 300);
    let mut l = d.show();
    l.toggle_star(0);
    let name = l.photos[0].path.clone();
    drop(l);
    let l = d.show();
    let hits = wallfly::arrange::matching(&l.photos, "starred");
    assert_eq!(hits.len(), 1);
    assert_eq!(l.photos[hits[0] as usize].path, name);
}

#[test]
fn two_windows_do_not_spoil_each_others_cache() {
    let d = desk();
    for i in 0..8 {
        picture(&d.photos.join(format!("{i}.jpg")), [30 * i, 90, 200], 300, 300);
    }
    let (mut a, mut b) = (d.open(), d.open());
    assert_ne!(a.pack, b.pack);
    a.set_roots(vec![d.photos.clone()]);
    b.set_roots(vec![d.photos.clone()]);
    settle(&mut a);
    settle(&mut b);
    assert_eq!((shown(&a).len(), shown(&b).len()), (8, 8));
}

#[test]
fn nested_folders_count_once_and_can_be_taken_away() {
    let d = desk();
    picture(&d.photos.join("in/1.jpg"), [200, 30, 30], 300, 300);
    let other = d.photos.with_file_name("other");
    picture(&other.join("2.jpg"), [30, 30, 200], 300, 300);
    let mut l = d.open();
    l.set_roots(vec![d.photos.join("in"), d.photos.clone(), d.photos.join("in"), other.clone()]);
    settle(&mut l);
    assert_eq!(l.roots.len(), 2);
    assert_eq!(shown(&l).len(), 2);
    l.set_roots(vec![other]);
    settle(&mut l);
    assert_eq!(shown(&l).len(), 1);
}

#[test]
fn photos_are_never_written_to() {
    let d = desk();
    let p = d.photos.join("1.jpg");
    picture(&p, [200, 30, 30], 300, 300);
    let before = (std::fs::read(&p).unwrap(), std::fs::metadata(&p).unwrap().modified().unwrap());
    let mut l = d.show();
    l.toggle_star(0);
    drop(l);
    assert_eq!(before, (std::fs::read(&p).unwrap(), std::fs::metadata(&p).unwrap().modified().unwrap()));
    assert_eq!(std::fs::read_dir(&d.photos).unwrap().count(), 1, "nothing added beside the photos");
}
