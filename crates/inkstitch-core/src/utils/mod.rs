//! Shared helpers (ports of `lib/utils/*.py` from Ink/Stitch,
//! GPL-3.0-or-later, © Ink/Stitch authors).

pub mod clamp_path;
pub mod geometry;
pub mod list;
pub mod prng;
pub mod py_set;
pub mod smoothing;
pub mod string;

pub use crate::geom::Point;
