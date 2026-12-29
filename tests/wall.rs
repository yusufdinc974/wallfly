//! Where photos hang, how the view moves, who gets texture space.
use std::path::PathBuf;
use wallfly::arrange::{Order, arrange, matching};
use wallfly::camera::{Camera, View};
use wallfly::library::{Photo, State, plain};
use wallfly::tour::{Act, parse};
use wallfly::wall::{Flock, Slots};

fn photo(i: usize) -> Photo {
    let k = i.wrapping_mul(2_654_435_769) >> 7;
    let country = ["Türkiye", "Germany", "Iceland", ""][k % 4];
    let mut p = Photo {
        path: PathBuf::from(format!("/photos/{}/IMG_{i}.jpg", k % 9)),
        bytes: 1,
        mtime: 0,
        state: State::Ready,
        size: (400, 300),
        taken: 1_400_000_000 + (k % 400_000_000) as i64,
        dated: true,
        camera: "Pixel 8".into(),
        city: if country.is_empty() { String::new() } else { format!("Town {}", k % 5) },
        region: String::new(),
        country: country.into(),
        colour: [(k % 100) as f32 / 100.0, (k % 7) as f32 * 0.03, (k % 360) as f32],
        star: false,
        thumbs: (0, 0, 0),
        words: String::new(),
    };
    p.words = plain(&format!("{} {} {}", p.path.display(), p.country, p.camera));
    p
}

fn crowd(n: usize) -> Vec<Photo> {
    (0..n).map(photo).collect()
}

#[test]
fn every_photo_gets_its_own_cell_in_every_order() {
    for n in [1, 2, 3, 17, 500, 5000] {
        let photos = crowd(n);
        for order in Order::ALL {
            for aspect in [0.4, 1.0, 1.8, 3.5] {
                let l = arrange(&photos, (0..n as u32).collect(), order, aspect);
                assert_eq!(l.sequence.len(), n);
                let mut seen = std::collections::HashSet::new();
                let mut boxes: Vec<_> = l.cells.iter().map(|c| c.expect("placed")).collect();
                for c in &boxes {
                    assert!(c[0] >= 0.0 && c[1] >= 0.0 && c[0] + 1.0 <= l.w + 0.01 && c[1] + 1.0 <= l.h + 0.01, "{order:?} {n}: {c:?} outside {} x {}", l.w, l.h);
                    assert!(seen.insert([c[0].to_bits(), c[1].to_bits()]));
                }
                // No two overlap: sweep by x.
                if n <= 500 {
                    boxes.sort_by(|a, b| a[0].total_cmp(&b[0]));
                    for (i, a) in boxes.iter().enumerate() {
                        for b in boxes[i + 1..].iter().take_while(|b| b[0] < a[0] + 0.999) {
                            assert!((a[1] - b[1]).abs() > 0.999, "{order:?}: {a:?} on {b:?}");
                        }
                    }
                }
                assert_eq!(l.sections.iter().map(|s| s.count).sum::<usize>(), if order == Order::Colour { 0 } else { n });
            }
        }
    }
}

#[test]
fn a_big_wall_uses_the_window_well() {
    let photos = crowd(5000);
    for order in Order::ALL {
        let aspect = 1.8f32;
        let l = arrange(&photos, (0..5000).collect(), order, aspect);
        let cell = (aspect / l.w).min(1.0 / l.h);
        let used = 5000.0 * cell * cell / aspect;
        assert!(used > 0.6, "{order:?} fills only {:.0}%", used * 100.0);
    }
}

#[test]
fn time_runs_forward_and_place_puts_strangers_last() {
    let photos = crowd(800);
    let l = arrange(&photos, (0..800).collect(), Order::Time, 1.5);
    assert!(l.sequence.windows(2).all(|w| photos[w[0] as usize].taken <= photos[w[1] as usize].taken));
    let years: Vec<_> = l.sections.iter().map(|s| s.title.clone()).collect();
    let mut sorted = years.clone();
    sorted.sort();
    assert_eq!(years, sorted);
    let l = arrange(&photos, (0..800).collect(), Order::Place, 1.5);
    assert_eq!(l.sections.last().unwrap().title, "Somewhere");
}

#[test]
fn nothing_to_show_is_not_a_crash() {
    for o in Order::ALL {
        assert!(arrange(&crowd(3), vec![], o, 1.5).sequence.is_empty());
        assert!(arrange(&[], vec![], o, 1.5).cells.is_empty());
    }
}

#[test]
fn search_matches_word_starts_ignoring_case_and_accents() {
    let mut p = crowd(4);
    p[0].words = plain("Kadıköy Istanbul Türkiye March 2023 IMG_77.jpg");
    p[1].words = plain("København Denmark 2022");
    p[2].words = plain("Trip/Marrakesh 2023");
    p[3].words = plain("istanbul 2023");
    p[3].state = State::Gone;
    assert_eq!(matching(&p, "KADIKOY"), [0]);
    assert_eq!(matching(&p, "turkiye 2023"), [0]);
    assert_eq!(matching(&p, "mar"), [0, 2]);
    assert_eq!(matching(&p, "kobenhavn"), [1]);
    assert_eq!(matching(&p, "istanbul"), [0]);
    assert_eq!(matching(&p, "  "), [0, 1, 2]);
    assert_eq!(matching(&p, "img_77"), [0]);
    assert!(matching(&p, "paris").is_empty());
}

#[test]
fn flights_land_exactly_and_never_jump() {
    let views = [(0.0, 0.0, 3.0), (200.0, 100.0, 900.0), (200.3, 100.0, 900.0), (5.0, 90.0, 20.0), (5.0, 90.0, 2000.0)];
    for a in views {
        for b in views {
            let v = |t: (f64, f64, f64)| View { x: t.0, y: t.1, scale: t.2 };
            let mut c = Camera::new();
            c.jump(v(a));
            c.fly(v(b));
            let mut steps = 0;
            while c.moving() {
                let was = c.view;
                c.step(1.0 / 120.0);
                assert!(c.view.scale.is_finite() && c.view.scale > 0.0 && c.view.x.is_finite());
                let k = was.scale.min(c.view.scale);
                assert!((c.view.x - was.x).hypot(c.view.y - was.y) * k < 260.0, "jumped {a:?} to {b:?}");
                assert!((c.view.scale / was.scale).ln().abs() < 0.4, "lurched {a:?} to {b:?}");
                steps += 1;
                assert!(steps < 1000);
            }
            assert_eq!(c.view, v(b));
        }
    }
}

#[test]
fn zooming_keeps_the_point_under_the_pointer() {
    let mut c = Camera::new();
    c.jump(View { x: 40.0, y: 30.0, scale: 10.0 });
    let before = c.to_wall(200.0, 650.0);
    for _ in 0..5 {
        c.zoom_at(1.5, 200.0, 650.0);
        c.step(0.016);
    }
    while c.moving() {
        c.step(0.016);
    }
    let after = c.to_wall(200.0, 650.0);
    assert!((before.0 - after.0).abs() < 1e-6 && (before.1 - after.1).abs() < 1e-6);
    assert!((c.view.scale - 10.0 * 1.5f64.powi(5)).abs() < 0.01);
}

#[test]
fn slots_go_to_what_is_on_screen() {
    let mut s = Slots::new(3);
    for id in 0..3 {
        assert_eq!(s.claim(id).unwrap().1, None);
    }
    assert!(s.claim(9).is_none(), "all three are on screen this frame");
    s.tick();
    s.touch(0);
    s.touch(2);
    assert_eq!(s.claim(9).unwrap().1, Some(1), "the one off screen loses its place");
    assert!(!s.touch(1) && s.touch(9));
    s.forget(0);
    assert_eq!(s.claim(5).unwrap().1, None);
    assert_eq!(s.len(), 3);
}

#[test]
fn photos_turn_round_mid_flight_without_jumping() {
    let mut f = Flock::default();
    let a = [Some([0.0, 0.0]), Some([5.0, 5.0]), None];
    f.send(9.0, &a, [1.0; 3].into_iter(), 10.0, false);
    f.send(9.0, &[Some([9.0, 0.0]), None, Some([1.0, 1.0])], [1.0; 3].into_iter(), 10.0, false);
    let mid: Vec<_> = (0..3).map(|i| f.at(i, 0.6)).collect();
    f.send(0.6, &a, [1.0; 3].into_iter(), 10.0, false);
    for (i, m) in mid.iter().enumerate().filter(|(_, m)| m[2] > 0.001) {
        assert_eq!(f.at(i, 0.0), *m);
    }
    for (i, c) in a.iter().enumerate() {
        let end = f.at(i, 9.0);
        assert_eq!(end[2], if c.is_some() { 1.0 } else { 0.0 });
        if let Some(c) = c {
            assert_eq!([end[0], end[1]], *c);
        }
    }
}

#[test]
fn tours_are_read_or_refused_clearly() {
    let t = parse("# hello\n0 home\n1.5 order color\n2 search kyoto 2023\n3 photo 12\n4 end\n").unwrap();
    assert_eq!(t[1], (1.5, Act::Order(Order::Colour)));
    assert_eq!(t[2].1, Act::Search("kyoto 2023".into()));
    assert!(parse("1 dance").unwrap_err().contains("line 1"));
    assert!(parse("2 home\n1 home").is_err());
}
