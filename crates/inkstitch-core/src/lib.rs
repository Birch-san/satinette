//! Stitch generation engine.
//!
//! A Rust port of the embroidery algorithms of [Ink/Stitch](https://inkstitch.org)
//! (GPL-3.0-or-later), decoupled from any drawing application: front ends
//! build a [`design::Design`] and get back a [`plan::StitchPlan`].

pub mod design;
pub mod elements;
pub mod error;
pub mod geom;
pub mod kernel;
pub mod lock;
pub mod named_colors;
pub mod params;
pub mod plan;
pub mod prepare;
pub mod schema;
pub mod stitches;
pub mod svgpath;
pub mod tartan;
pub mod tiles;
pub mod utils;

pub use design::{Color, Design, Metadata, SourceObject};
pub use elements::{generate_stitch_groups, Element, ElementKind};

/// Stitch a design: knock-out and automatic order first (when the design's
/// metadata turns them on; see [`prepare`]), then Ink/Stitch's elements.
/// Stitch sources refer to `design`'s objects.
pub fn generate_stitch_plan(design: &Design) -> (StitchPlan, Vec<elements::ElementIssue>) {
    let (plan, issues, _) = prepare::generate(design);
    (plan, issues)
}
pub use error::{Error, Result};
pub use geom::{Point, PIXELS_PER_MM};
pub use plan::{ColorBlock, Stitch, StitchGroup, StitchPlan, Tags};
