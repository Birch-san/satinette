//! Fixture helper: print the colours for which a palette's best and
//! second-best threads are closest to a tie (smallest delta-E gap), i.e. the
//! lookups most sensitive to the exact colour arithmetic.
//!
//! `cargo run --release -p thread-palettes --example near_ties -- "Madeira Rayon" 150 [stride]`

use inkstitch_core::Color;
use thread_palettes::lab::{delta_e_cie1994, srgb_to_lab};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let name = args.get(1).map(String::as_str).unwrap_or("Madeira Rayon");
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(150);
    let stride: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    let Some(palette) = thread_palettes::palette(name) else {
        eprintln!("no such palette: {name}");
        std::process::exit(1);
    };
    let labs: Vec<_> = palette.threads().iter().map(|t| srgb_to_lab(t.color.r, t.color.g, t.color.b)).collect();
    let mut gaps: Vec<(f64, u32)> = Vec::new();
    for rgb in (0u32..1 << 24).step_by(stride) {
        let c = Color::new((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let target = srgb_to_lab(c.r, c.g, c.b);
        let (mut best, mut second) = (f64::INFINITY, f64::INFINITY);
        for &lab in &labs {
            let d = delta_e_cie1994(lab, target, 2.0);
            if d < best {
                second = best;
                best = d;
            } else if d < second {
                second = d;
            }
        }
        gaps.push((second - best, rgb));
    }
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (gap, rgb) in gaps.iter().take(count) {
        println!("#{rgb:06x} {gap:e}");
    }
}
