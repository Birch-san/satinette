//! Thread palettes for colour settings: the same `.ase` files as in the
//! repository's `palettes/` folder (the ones imported into Affinity), built
//! into the app.

use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct Swatch {
    /// As in the palette, e.g. "1842 Fire Blue".
    pub name: String,
    pub rgb: [u8; 3],
}

#[derive(Clone, Debug)]
pub struct Palette {
    pub name: &'static str,
    pub swatches: Vec<Swatch>,
}

/// Your thread boxes first, then the whole Rayon range.
const EMBEDDED: [(&str, &[u8]); 4] = [
    ("Madeira Polyneon 40 box 8045", include_bytes!("../../../palettes/Madeira Polyneon 40 box 8045.ase")),
    ("Madeira Rayon 40 box 8040 plus extras", include_bytes!("../../../palettes/Madeira Rayon 40 box 8040 plus extras.ase")),
    ("Madeira Rayon 40 box 8040", include_bytes!("../../../palettes/Madeira Rayon 40 box 8040.ase")),
    ("Madeira Rayon (all)", include_bytes!("../../../palettes/Madeira Rayon.ase")),
];

pub fn all() -> &'static [Palette] {
    static PALETTES: OnceLock<Vec<Palette>> = OnceLock::new();
    PALETTES.get_or_init(|| EMBEDDED.iter().map(|&(name, bytes)| Palette { name, swatches: read_ase(bytes).unwrap_or_default() }).collect())
}

/// The swatch with exactly this colour, with its palette's name.
pub fn find(rgb: [u8; 3]) -> Option<(&'static str, &'static Swatch)> {
    all().iter().find_map(|p| p.swatches.iter().find(|s| s.rgb == rgb).map(|s| (p.name, s)))
}

/// Read the RGB colours of an Adobe Swatch Exchange file (other colour
/// models and group markers are skipped).
pub fn read_ase(data: &[u8]) -> Option<Vec<Swatch>> {
    let u16_at = |i: usize| Some(u16::from_be_bytes(data.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_be_bytes(data.get(i..i + 4)?.try_into().ok()?));
    let f32_at = |i: usize| Some(f32::from_be_bytes(data.get(i..i + 4)?.try_into().ok()?));
    if data.get(0..4)? != b"ASEF" {
        return None;
    }
    let count = u32_at(8)? as usize;
    let mut out = Vec::new();
    let mut i = 12;
    for _ in 0..count {
        let kind = u16_at(i)?;
        let len = u32_at(i + 2)? as usize;
        let body = i + 6;
        i = body + len;
        if kind != 0x0001 {
            continue;
        }
        let chars = u16_at(body)? as usize;
        let units: Vec<u16> = (0..chars).map(|k| u16_at(body + 2 + 2 * k)).collect::<Option<_>>()?;
        let name = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
        let model = body + 2 + 2 * chars;
        if data.get(model..model + 4)? != b"RGB " {
            continue;
        }
        let c = |k: usize| f32_at(model + 4 + 4 * k).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        out.push(Swatch { name, rgb: [c(0)?, c(1)?, c(2)?] });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_palettes_load() {
        let p = all();
        assert_eq!(p[0].swatches.len(), 18);
        assert_eq!(p[1].swatches.len(), 24);
        assert_eq!(p[2].swatches.len(), 18);
        assert_eq!(p[3].swatches.len(), 357);
        let fire = p[0].swatches.iter().find(|s| s.name.starts_with("1842")).unwrap();
        assert_eq!(fire.rgb, [0, 85, 149]);
        assert_eq!(find([0, 85, 149]).map(|(p, s)| (p, s.name.as_str())), Some(("Madeira Polyneon 40 box 8045", "1842 Fire Blue")));
    }
}
