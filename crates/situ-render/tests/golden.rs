//! Renders a fixed scene and compares it with a stored image, so unintended
//! changes to the picture show up in review.
//!
//! Run with `UPDATE_GOLDEN=1` to accept the current output.

use std::path::PathBuf;

use situ_core::geo::{Projection, View};
use situ_core::sector::SectorData;
use situ_core::store::TrafficStore;
use situ_render::tiny_skia::Pixmap;
use situ_render::{PreparedSector, Rasterizer, Style};
use situ_sim::Generator;

/// Channel difference above which a pixel counts as different. Anti-aliased
/// edges may differ slightly between CPU architectures.
const CHANNEL_TOLERANCE: i32 = 40;
/// Share of pixels allowed to differ before the test fails.
const MAX_DIFFERENT: f64 = 0.002;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn render_scene(scale: f32) -> Pixmap {
    // The same pixels on every machine, whatever fonts it has.
    std::env::set_var("SITUSCOPE_BUNDLED_FONTS", "1");
    let sector = SectorData::load(&fixture("demo.sct")).unwrap();
    assert_eq!(sector.skipped_lines, 0);
    let projection = Projection::new(sector.default_center().unwrap());
    let style = Style {
        scale,
        ..Style::default()
    };
    let prepared = PreparedSector::new(&sector, &projection, &style);

    let mut store = TrafficStore::new();
    let mut generator = Generator::new(42, 30);
    store.apply(Generator::hello(), 0.0);
    for msg in generator.snapshot() {
        store.apply(msg, 0.0);
    }
    // A few updates five seconds apart, for history dots.
    for i in 1..=6 {
        for msg in generator.step(5.0) {
            store.apply(msg, i as f64 * 5.0);
        }
    }

    let (w, h) = ((900.0 * scale) as u32, (600.0 * scale) as u32);
    let view = View::new(w as f64, h as f64, 3.0 * scale as f64);
    let list = situ_render::scope::build(Some(&prepared), &store, &projection, &view, &style);
    Rasterizer::new().render(&list, w, h).unwrap()
}

fn check(name: &str, actual: &Pixmap) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        actual.save_png(&path).unwrap();
        return;
    }
    let expected = Pixmap::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; run with UPDATE_GOLDEN=1", path.display()));
    assert_eq!(
        (expected.width(), expected.height()),
        (actual.width(), actual.height()),
        "size changed"
    );
    let (expected_px, _) = expected.data().as_chunks::<4>();
    let (actual_px, _) = actual.data().as_chunks::<4>();
    let different = expected_px
        .iter()
        .zip(actual_px)
        .filter(|(a, b)| {
            a.iter()
                .zip(*b)
                .any(|(x, y)| (*x as i32 - *y as i32).abs() > CHANNEL_TOLERANCE)
        })
        .count();
    let share = different as f64 / (actual.width() * actual.height()) as f64;
    if share > MAX_DIFFERENT {
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        actual.save_png(&out).unwrap();
        panic!(
            "{name}: {:.2}% of pixels differ from the golden image; actual output saved to {}",
            share * 100.0,
            out.display()
        );
    }
}

#[test]
fn scope_matches_golden() {
    check("scope.png", &render_scene(1.0));
}

#[test]
fn scope_matches_golden_at_2x() {
    check("scope@2x.png", &render_scene(2.0));
}
