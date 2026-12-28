//! Embroidery machine file formats.
//!
//! Turns an engine [`StitchPlan`] into embroidery machine files. This is a
//! Rust port of the parts of [pystitch](https://github.com/inkstitch/pystitch)
//! 1.0.1 (a fork of pyembroidery by Tatarize, MIT licence) that
//! [Ink/Stitch](https://inkstitch.org)'s `lib/output.py`
//! (`write_embroidery_file`, GPL-3.0-or-later) exercises: the pattern
//! container, the encoder ("Transcoder"), the Janome JEF writer and reader, and
//! the PES, DST, EXP, VP3, XXX and CSV writers. The goal is byte-identical output.
//!
//! Layering, as in pystitch:
//!
//! 1. [`build_pattern`] writes the plan as middle-level commands
//!    (`NEEDLE_AT`, `JUMP`, `TRIM`, `STOP`, `COLOR_CHANGE`, `END`) in px.
//! 2. [`encoder::Transcoder`] applies the transform (origin, px → 1/10 mm,
//!    rotation) and the limits of the target format.
//! 3. The format's module ([`pes::write`], [`dst::write`], [`jef::write`], …)
//!    serialises the encoded pattern.

pub mod constants;
pub mod csv;
pub mod dst;
pub mod encoder;
pub mod exp;
pub mod jef;
pub mod matrix;
pub mod pattern;
pub mod pes;
pub mod thread;
pub mod vp3;
mod write_helper;
pub mod xxx;

use inkstitch_core::{Design, Stitch, StitchPlan, PIXELS_PER_MM};

pub use encoder::EncoderSettings;
pub use jef::{read_jef, read_jef_header, read_jef_with, JefDate, JefHeader, JefHoop, JefReadSettings};
pub use pattern::{EmbPattern, EmbStitch};
pub use thread::EmbThread;

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    /// The stitch plan has no stitches (Ink/Stitch refuses such a document
    /// before it gets to the writer).
    #[error("the stitch plan is empty")]
    EmptyPlan,
    #[error("encoding failed: {0}")]
    Encode(String),
    #[error("writing failed: {0}")]
    Write(String),
    /// The format counts colours in one byte.
    #[error("the design has {0} thread changes; this format allows at most 255")]
    TooManyColorChanges(usize),
    #[error("reading failed: {0}")]
    Read(String),
}

/// Output formats. (pystitch supports a few more; each needs its writer's
/// class-level encoder settings in [`Format::encoder_defaults`] and a
/// serialiser in [`write_encoded_pattern`].)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Format {
    /// Brother / Babylock `.pes`.
    Pes,
    /// Tajima `.dst`, which most commercial machines read.
    Dst,
    /// Janome `.jef`.
    Jef,
    /// Bernina / Melco `.exp`.
    Exp,
    /// Husqvarna Viking / Pfaff `.vp3`.
    Vp3,
    /// Singer `.xxx`.
    Xxx,
    /// pystitch's CSV stitch dump, written the way Ink/Stitch asks for it:
    /// no splitting of long stitches, so rows match the stitch plan.
    Csv,
}

impl Format {
    pub const ALL: &'static [Format] = &[Format::Pes, Format::Dst, Format::Jef, Format::Exp, Format::Vp3, Format::Xxx, Format::Csv];

    /// Case-insensitive, with or without the leading dot.
    pub fn from_extension(ext: &str) -> Option<Format> {
        let ext = ext.trim_start_matches('.');
        Format::ALL.iter().copied().find(|f| f.extension().eq_ignore_ascii_case(ext))
    }

    pub fn extension(&self) -> &'static str {
        match self {
            Format::Pes => "pes",
            Format::Dst => "dst",
            Format::Jef => "jef",
            Format::Exp => "exp",
            Format::Vp3 => "vp3",
            Format::Xxx => "xxx",
            Format::Csv => "csv",
        }
    }

    /// What people know the format by: whose machines read it.
    pub fn label(&self) -> &'static str {
        match self {
            Format::Pes => "Brother, Babylock",
            Format::Dst => "Tajima, most commercial machines",
            Format::Jef => "Janome, Elna",
            Format::Exp => "Bernina, Melco",
            Format::Vp3 => "Husqvarna Viking, Pfaff",
            Format::Xxx => "Singer",
            Format::Csv => "Stitch list",
        }
    }

    /// Whether the file says which thread each colour block uses. Without it
    /// the machine stops at the right places but shows colours of its own.
    pub fn has_thread_colors(&self) -> bool {
        !matches!(self, Format::Dst | Format::Exp)
    }

    /// The encoder settings `EmbPattern.write_embroidery` derives from the
    /// writer module's class-level constants (`MAX_STITCH_DISTANCE`,
    /// `FULL_JUMP`, `ROUND`, …) when the caller's settings do not have the key.
    pub fn encoder_defaults(&self) -> EncoderSettings {
        match self {
            Format::Jef => EncoderSettings {
                max_jump: jef::MAX_JUMP_DISTANCE,
                max_stitch: jef::MAX_STITCH_DISTANCE,
                full_jump: jef::FULL_JUMP,
                round: jef::ROUND,
                sequin_contingency: jef::SEQUIN_CONTINGENCY,
                ..EncoderSettings::default()
            },
            Format::Pes => EncoderSettings {
                max_jump: pes::MAX_JUMP_DISTANCE,
                max_stitch: pes::MAX_STITCH_DISTANCE,
                full_jump: pes::FULL_JUMP,
                round: pes::ROUND,
                sequin_contingency: pes::SEQUIN_CONTINGENCY,
                ..EncoderSettings::default()
            },
            Format::Dst => EncoderSettings {
                max_jump: dst::MAX_JUMP_DISTANCE,
                max_stitch: dst::MAX_STITCH_DISTANCE,
                full_jump: dst::FULL_JUMP,
                round: dst::ROUND,
                sequin_contingency: dst::SEQUIN_CONTINGENCY,
                ..EncoderSettings::default()
            },
            Format::Exp => EncoderSettings {
                max_jump: exp::MAX_JUMP_DISTANCE,
                max_stitch: exp::MAX_STITCH_DISTANCE,
                full_jump: exp::FULL_JUMP,
                round: exp::ROUND,
                sequin_contingency: exp::SEQUIN_CONTINGENCY,
                ..EncoderSettings::default()
            },
            Format::Vp3 => EncoderSettings {
                max_jump: vp3::MAX_JUMP_DISTANCE,
                max_stitch: vp3::MAX_STITCH_DISTANCE,
                full_jump: vp3::FULL_JUMP,
                sequin_contingency: vp3::SEQUIN_CONTINGENCY,
                ..EncoderSettings::default()
            },
            Format::Xxx => EncoderSettings {
                max_jump: xxx::MAX_JUMP_DISTANCE,
                max_stitch: xxx::MAX_STITCH_DISTANCE,
                full_jump: xxx::FULL_JUMP,
                round: xxx::ROUND,
                ..EncoderSettings::default()
            },
            Format::Csv => EncoderSettings {
                writes_speeds: csv::WRITES_SPEEDS,
                sequin_contingency: csv::SEQUIN_CONTINGENCY,
                ..EncoderSettings::default()
            },
        }
    }
}

/// Caller settings for [`write_plan`]. `Default` mirrors what Ink/Stitch's
/// output extension passes; the `Option` fields override values that
/// otherwise come from the format ([`Format::encoder_defaults`]) or from
/// Ink/Stitch's per-format rules, like extra `--key=value` arguments of the
/// output extension would.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteSettings {
    /// JEF header timestamp. `None` = now, local time.
    pub date: Option<JefDate>,
    /// Write trims (JEF: as three zero-length jumps). Ink/Stitch passes true.
    pub trims: bool,
    /// JEF hoop code. `None` = pystitch's automatic selection by design size.
    pub hoop: Option<JefHoop>,
    /// JEF and DST `trim_at`: how many jumps make one trim.
    pub trim_at: usize,
    /// Force a jump to the first stitch at the start and after each trim even
    /// when it is within stitch range. Ink/Stitch passes true.
    pub full_jump: bool,
    /// Longest stitch in 1/10 mm (JEF: 127, DST: 121, PES: 2047, …; CSV: unlimited).
    pub max_stitch: Option<f64>,
    /// Longest jump in 1/10 mm (JEF: 127, DST: 121, PES: 2047, …; CSV: unlimited).
    pub max_jump: Option<f64>,
    /// Emit a TRIM before each colour change (default false).
    pub explicit_trim: Option<bool>,
    /// Round coordinates to whole 1/10 mm while encoding (all but VP3 and CSV do by default).
    pub round: Option<bool>,
    /// Encoder tie-on of three small stitches (Ink/Stitch makes its own lock
    /// stitches and leaves this off).
    pub tie_on: bool,
    /// Encoder tie-off of three small stitches.
    pub tie_off: bool,
    /// How over-long stitches are split: `CONTINGENCY_LONG_STITCH_JUMP_NEEDLE`
    /// (default: jumps, then one stitch), `…_SEW_TO` (intermediate stitches)
    /// or `…_NONE`. Ink/Stitch emits `NEEDLE_AT` commands, which always use
    /// jumps regardless of this.
    pub long_stitch_contingency: Option<u32>,
}

impl Default for WriteSettings {
    fn default() -> Self {
        WriteSettings {
            date: None,
            trims: true,
            hoop: None,
            trim_at: 3,
            full_jump: true,
            max_stitch: None,
            max_jump: None,
            explicit_trim: None,
            round: None,
            tie_on: false,
            tie_off: false,
            long_stitch_contingency: None,
        }
    }
}

/// `os.path.splitext(name)[0]`
fn splitext_stem(name: &str) -> &str {
    let base_start = name.rfind('/').map(|i| i + 1).unwrap_or(0);
    let base = &name[base_start..];
    match base.rfind('.') {
        // leading dots do not start an extension
        Some(dot) if base[..dot].chars().any(|c| c != '.') => &name[..base_start + dot],
        _ => name,
    }
}

/// `get_command`
fn get_command(stitch: &Stitch) -> u32 {
    if stitch.jump {
        constants::JUMP
    } else if stitch.trim {
        constants::TRIM
    } else if stitch.color_change {
        constants::COLOR_CHANGE
    } else if stitch.stop {
        constants::STOP
    } else {
        constants::NEEDLE_AT
    }
}

/// The first half of `write_embroidery_file`: the plan as an un-encoded
/// pattern in px. One thread per colour block; every stitch becomes a
/// `NEEDLE_AT` or its command; a stop is preceded by a jump to the design's
/// `stop_position` if it has one; `END` at the last stitch.
pub fn build_pattern(plan: &StitchPlan, design: &Design) -> EmbPattern {
    let mut pattern = EmbPattern::new();
    pattern.stitches.reserve(plan.num_stitches() + 1);

    // For later use when writing .dst header title field.
    pattern.metadata("name", splitext_stem(&design.name));

    let mut last = Stitch::new(0.0, 0.0);
    for color_block in &plan.color_blocks {
        let c = color_block.color;
        // `color.pystitch_thread`. The name / number / manufacturer /
        // description / chart come from Ink/Stitch's thread palette match,
        // which the engine's colours do not carry: they stay `None`.
        pattern.add_thread(EmbThread::from_rgb(c.r, c.g, c.b));

        for stitch in &color_block.stitches {
            if stitch.stop {
                // jump_to_stop_point
                if let Some(p) = design.stop_position {
                    pattern.add_stitch_absolute(constants::JUMP, p.x, p.y);
                }
            }
            pattern.add_stitch_absolute(get_command(stitch), stitch.x, stitch.y);
            last = *stitch;
        }
    }
    pattern.add_stitch_absolute(constants::END, last.x, last.y);
    pattern
}

/// The settings half of `write_embroidery_file` merged with the writer's
/// defaults as `EmbPattern.write_embroidery` does: translate by minus the
/// origin (the design's `origin` command, else the centre of the stitch
/// plan's bounding box), scale px → 1/10 mm, rotate by `rotate_on_export`.
pub fn encoder_settings(
    plan: &StitchPlan,
    design: &Design,
    format: Format,
    settings: &WriteSettings,
) -> Result<EncoderSettings, FormatError> {
    // convert from pixels to millimeters
    // also multiply by 10 to get tenths of a millimeter as required by pystitch
    let scale = 10.0 / PIXELS_PER_MM;

    let origin = match design.origin {
        Some(p) => (p.x, p.y),
        None => {
            let (minx, miny, maxx, maxy) = plan.bounding_box().ok_or(FormatError::EmptyPlan)?;
            ((maxx + minx) / 2.0, (maxy + miny) / 2.0)
        }
    };

    let mut enc = format.encoder_defaults();
    // correct for the origin (`-origin` is `origin * -1`)
    enc.translate = Some((origin.0 * -1.0, origin.1 * -1.0));
    enc.scale = Some((scale, scale));
    enc.rotate = Some(design.metadata.rotate_on_export);
    // This forces a jump at the start of the design and after each trim,
    // even if we're close enough not to need one.
    enc.full_jump = settings.full_jump;

    if format == Format::Csv {
        // Special treatment for CSV: instruct pystitch not to do any post-
        // processing.  This will allow the user to match up stitch numbers seen
        // in the simulator with commands in the CSV.
        enc.max_stitch = f64::INFINITY;
        enc.max_jump = f64::INFINITY;
        enc.explicit_trim = false;
    }

    if let Some(v) = settings.max_stitch {
        enc.max_stitch = v;
    }
    if let Some(v) = settings.max_jump {
        enc.max_jump = v;
    }
    if let Some(v) = settings.explicit_trim {
        enc.explicit_trim = v;
    }
    if let Some(v) = settings.round {
        enc.round = v;
    }
    if settings.tie_on {
        enc.tie_on = constants::CONTINGENCY_TIE_ON_THREE_SMALL;
    }
    if settings.tie_off {
        enc.tie_off = constants::CONTINGENCY_TIE_OFF_THREE_SMALL;
    }
    if let Some(v) = settings.long_stitch_contingency {
        enc.long_stitch_contingency = v;
    }
    Ok(enc)
}

/// The plan as the encoded pattern that the writer of `format` serialises:
/// coordinates in 1/10 mm relative to the origin, low-level commands only.
/// This is what the machine will do, so it is also the right input for a
/// faithful preview.
pub fn encode_plan(plan: &StitchPlan, design: &Design, format: Format, settings: &WriteSettings) -> Result<EmbPattern, FormatError> {
    let pattern = build_pattern(plan, design);
    let enc = encoder_settings(plan, design, format, settings)?;
    pattern.get_normalized_pattern(&enc)
}

/// Serialise an already encoded pattern.
pub fn write_encoded_pattern(pattern: &mut EmbPattern, format: Format, settings: &WriteSettings) -> Result<Vec<u8>, FormatError> {
    match format {
        Format::Jef => jef::write(
            pattern,
            &jef::JefWriteSettings { trims: settings.trims, trim_at: settings.trim_at, date: settings.date, hoop: settings.hoop },
        ),
        Format::Pes => pes::write(pattern),
        Format::Dst => dst::write(pattern, settings.trim_at),
        Format::Exp => Ok(exp::write(pattern)),
        Format::Vp3 => vp3::write(pattern),
        Format::Xxx => xxx::write(pattern),
        Format::Csv => Ok(csv::write(pattern)),
    }
}

/// Port of `lib/output.py` `write_embroidery_file`: builds the pattern from
/// the plan (threads per colour block, stitch commands, `stop_position`
/// jumps, END), applies origin translation (`design.origin` or the stitch
/// plan's bounding box centre), the px → 1/10 mm scale, `rotate_on_export`
/// and the full_jump / trims settings, runs the pystitch encoder, and writes
/// the format.
pub fn write_plan(plan: &StitchPlan, design: &Design, format: Format, settings: &WriteSettings) -> Result<Vec<u8>, FormatError> {
    let mut pattern = encode_plan(plan, design, format, settings)?;
    write_encoded_pattern(&mut pattern, format, settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert_eq!(Format::from_extension("jef"), Some(Format::Jef));
        assert_eq!(Format::from_extension(".JEF"), Some(Format::Jef));
        assert_eq!(Format::from_extension("csv"), Some(Format::Csv));
        assert_eq!(Format::from_extension("PES"), Some(Format::Pes));
        assert_eq!(Format::from_extension("hus"), None);
        assert_eq!(Format::Jef.extension(), "jef");
    }

    #[test]
    fn splitext() {
        assert_eq!(splitext_stem("whale-50mm-wide copy.svg"), "whale-50mm-wide copy");
        assert_eq!(splitext_stem("a.b.svg"), "a.b");
        assert_eq!(splitext_stem("noext"), "noext");
        assert_eq!(splitext_stem(".hidden"), ".hidden");
        assert_eq!(splitext_stem("dir.d/name"), "dir.d/name");
        assert_eq!(splitext_stem(""), "");
    }
}
