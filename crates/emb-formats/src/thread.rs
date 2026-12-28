//! Threads and the Janome and Brother palettes
//! (port of pystitch `EmbThread.py`, `EmbThreadJef.py` and `EmbThreadPec.py`).

/// Port of `EmbThread`. Only the 24-bit colour takes part in JEF output; the
/// text fields are printed by the CSV writer.
#[derive(Clone, Debug, Default)]
pub struct EmbThread {
    /// 0xRRGGBB
    pub color: u32,
    pub description: Option<String>,
    pub catalog_number: Option<String>,
    pub details: Option<String>,
    pub brand: Option<String>,
    pub chart: Option<String>,
    pub weight: Option<String>,
}

impl PartialEq for EmbThread {
    /// `EmbThread.__eq__`: colour (24 bit) and every text field.
    fn eq(&self, other: &EmbThread) -> bool {
        self.color & 0xFF_FFFF == other.color & 0xFF_FFFF
            && self.description == other.description
            && self.catalog_number == other.catalog_number
            && self.details == other.details
            && self.brand == other.brand
            && self.chart == other.chart
            && self.weight == other.weight
    }
}

impl EmbThread {
    pub fn from_color(color: u32) -> EmbThread {
        EmbThread { color, ..Default::default() }
    }
    pub fn from_rgb(r: u8, g: u8, b: u8) -> EmbThread {
        EmbThread::from_color(color_rgb(r, g, b))
    }
    #[inline]
    pub fn red(&self) -> u8 {
        ((self.color >> 16) & 0xFF) as u8
    }
    #[inline]
    pub fn green(&self) -> u8 {
        ((self.color >> 8) & 0xFF) as u8
    }
    #[inline]
    pub fn blue(&self) -> u8 {
        (self.color & 0xFF) as u8
    }
    /// `"#%02x%02x%02x"`
    pub fn hex_color(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.red(), self.green(), self.blue())
    }
    pub fn find_nearest_color_index(&self, values: &[Option<EmbThread>]) -> Option<usize> {
        find_nearest_color_index(self.color, values)
    }
}

pub fn color_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// `find_nearest_color_index`: index of the closest non-`None` entry; on a
/// tie the *later* entry wins (`<=`).
pub fn find_nearest_color_index(find_color: u32, values: &[Option<EmbThread>]) -> Option<usize> {
    let red = ((find_color >> 16) & 0xFF) as i64;
    let green = ((find_color >> 8) & 0xFF) as i64;
    let blue = (find_color & 0xFF) as i64;
    let mut closest_index = None;
    let mut current_closest_value = i64::MAX; // float("inf")
    for (current_index, t) in values.iter().enumerate() {
        let Some(t) = t else { continue };
        let dist = color_distance_red_mean(red, green, blue, t.red() as i64, t.green() as i64, t.blue() as i64);
        if dist <= current_closest_value {
            current_closest_value = dist;
            closest_index = Some(current_index);
        }
    }
    closest_index
}

/// `color_distance_red_mean` (https://www.compuphase.com/cmetric.htm), in
/// integer arithmetic exactly as the Python: `round()` there is
/// round-half-to-even.
pub fn color_distance_red_mean(r1: i64, g1: i64, b1: i64, r2: i64, g2: i64, b2: i64) -> i64 {
    let sum = r1 + r2;
    let half = sum / 2;
    let red_mean = if sum % 2 == 0 || half % 2 == 0 { half } else { half + 1 };
    let r = r1 - r2;
    let g = g1 - g2;
    let b = b1 - b2;
    (((512 + red_mean) * r * r) >> 8) + 4 * g * g + (((767 - red_mean) * b * b) >> 8)
}

/// The Janome palette in file-index order; index 0 is a placeholder (`None`
/// in `get_thread_set()`), so entry `i` of this table is palette index `i + 1`.
pub const JEF_THREADS: [(u32, &str, &str); 78] = [
    (0x000000, "Black", "002"),
    (0xFFFFFF, "White", "001"),
    (0xFFFF17, "Yellow", "204"),
    (0xFF6600, "Orange", "203"),
    (0x2F5933, "Olive Green", "219"),
    (0x237336, "Green", "226"),
    (0x65C2C8, "Sky", "217"),
    (0xAB5A96, "Purple", "208"),
    (0xF669A0, "Pink", "201"),
    (0xFF0000, "Red", "225"),
    (0xB1704E, "Brown", "214"),
    (0x0B2F84, "Blue", "207"),
    (0xE4C35D, "Gold", "003"),
    (0x481A05, "Dark Brown", "205"),
    (0xAC9CC7, "Pale Violet", "209"),
    (0xFCF294, "Pale Yellow", "210"),
    (0xF999B7, "Pale Pink", "211"),
    (0xFAB381, "Peach", "212"),
    (0xC9A480, "Beige", "213"),
    (0x970533, "Wine Red", "215"),
    (0xA0B8CC, "Pale Sky", "216"),
    (0x7FC21C, "Yellow Green", "218"),
    (0xE5E5E5, "Silver Gray", "220"),
    (0x889B9B, "Gray", "221"),
    (0x98D6BD, "Pale Aqua", "227"),
    (0xB2E1E3, "Baby Blue", "228"),
    (0x368BA0, "Powder Blue", "229"),
    (0x4F83AB, "Bright Blue", "230"),
    (0x386A91, "Slate Blue", "231"),
    (0x071650, "Navy Blue", "232"),
    (0xF999A2, "Salmon Pink", "233"),
    (0xF9676B, "Coral", "234"),
    (0xE3311F, "Burnt Orange", "235"),
    (0xE2A188, "Cinnamon", "236"),
    (0xB59474, "Umber", "237"),
    (0xE4CF99, "Blond", "238"),
    (0xFFCB00, "Sunflower", "239"),
    (0xE1ADD4, "Orchid Pink", "240"),
    (0xC3007E, "Peony Purple", "241"),
    (0x80004B, "Burgundy", "242"),
    (0x540571, "Royal Purple", "243"),
    (0xB10525, "Cardinal Red", "244"),
    (0xCAE0C0, "Opal Green", "245"),
    (0x899856, "Moss Green", "246"),
    (0x5C941A, "Meadow Green", "247"),
    (0x003114, "Dark Green", "248"),
    (0x5DAE94, "Aquamarine", "249"),
    (0x4CBF8F, "Emerald Green", "250"),
    (0x007772, "Peacock Green", "251"),
    (0x595B61, "Dark Gray", "252"),
    (0xFFFFF2, "Ivory White", "253"),
    (0xB15818, "Hazel", "254"),
    (0xCB8A07, "Toast", "255"),
    (0x986C80, "Salmon", "256"),
    (0x98692D, "Cocoa Brown", "257"),
    (0x4D3419, "Sienna", "258"),
    (0x4C330B, "Sepia", "259"),
    (0x33200A, "Dark Sepia", "260"),
    (0x523A97, "Violet Blue", "261"),
    (0x0D217E, "Blue Ink", "262"),
    (0x1E77AC, "Sola Blue", "263"),
    (0xB2DD53, "Green Dust", "264"),
    (0xF33689, "Crimson", "265"),
    (0xDE649E, "Floral Pink", "266"),
    (0x984161, "Wine", "267"),
    (0x4C5612, "Olive Drab", "268"),
    (0x4C881F, "Meadow", "269"),
    (0xE4DE79, "Mustard", "270"),
    (0xCB8A1A, "Yellow Ocher", "271"),
    (0xCBA21C, "Old Gold", "272"),
    (0xFF9805, "Honey Dew", "273"),
    (0xFCB257, "Tangerine", "274"),
    (0xFFE505, "Canary Yellow", "275"),
    (0xF0331F, "Vermilion", "202"),
    (0x1A842D, "Bright Green", "206"),
    (0x386CAE, "Ocean Blue", "222"),
    (0xE3C4B4, "Beige Gray", "223"),
    (0xE3AC81, "Bamboo", "224"),
];

/// `EmbThreadJef.get_thread_set()`: element 0 is `None`.
pub fn get_thread_set() -> Vec<Option<EmbThread>> {
    let mut set = Vec::with_capacity(JEF_THREADS.len() + 1);
    set.push(None);
    for (color, description, catalog_number) in JEF_THREADS {
        set.push(Some(EmbThread {
            color,
            description: Some(description.to_string()),
            catalog_number: Some(catalog_number.to_string()),
            details: None,
            brand: Some("Jef".to_string()),
            chart: Some("Jef".to_string()),
            weight: None,
        }));
    }
    set
}

/// `EmbThreadPec.py`: Brother's thread colours, which PES and PEC files name by
/// number (1–64).
const PEC_THREADS: [(u32, &str); 64] = [
    (0x0E1F7C, "Prussian Blue"),
    (0x0A55A3, "Blue"),
    (0x008777, "Teal Green"),
    (0x4B6BAF, "Cornflower Blue"),
    (0xED171F, "Red"),
    (0xD15C00, "Reddish Brown"),
    (0x913697, "Magenta"),
    (0xE49ACB, "Light Lilac"),
    (0x915FAC, "Lilac"),
    (0x9ED67D, "Mint Green"),
    (0xE8A900, "Deep Gold"),
    (0xFEBA35, "Orange"),
    (0xFFFF00, "Yellow"),
    (0x70BC1F, "Lime Green"),
    (0xBA9800, "Brass"),
    (0xA8A8A8, "Silver"),
    (0x7D6F00, "Russet Brown"),
    (0xFFFFB3, "Cream Brown"),
    (0x4F5556, "Pewter"),
    (0x000000, "Black"),
    (0x0B3D91, "Ultramarine"),
    (0x770176, "Royal Purple"),
    (0x293133, "Dark Gray"),
    (0x2A1301, "Dark Brown"),
    (0xF64A8A, "Deep Rose"),
    (0xB27624, "Light Brown"),
    (0xFCBBC5, "Salmon Pink"),
    (0xFE370F, "Vermilion"),
    (0xF0F0F0, "White"),
    (0x6A1C8A, "Violet"),
    (0xA8DDC4, "Seacrest"),
    (0x2584BB, "Sky Blue"),
    (0xFEB343, "Pumpkin"),
    (0xFFF36B, "Cream Yellow"),
    (0xD0A660, "Khaki"),
    (0xD15400, "Clay Brown"),
    (0x66BA49, "Leaf Green"),
    (0x134A46, "Peacock Blue"),
    (0x878787, "Gray"),
    (0xD8CCC6, "Warm Gray"),
    (0x435607, "Dark Olive"),
    (0xFDD9DE, "Flesh Pink"),
    (0xF993BC, "Pink"),
    (0x003822, "Deep Green"),
    (0xB2AFD4, "Lavender"),
    (0x686AB0, "Wisteria Violet"),
    (0xEFE3B9, "Beige"),
    (0xF73866, "Carmine"),
    (0xB54B64, "Amber Red"),
    (0x132B1A, "Olive Green"),
    (0xC70156, "Dark Fuchsia"),
    (0xFE9E32, "Tangerine"),
    (0xA8DEEB, "Light Blue"),
    (0x00673E, "Emerald Green"),
    (0x4E2990, "Purple"),
    (0x2F7E20, "Moss Green"),
    (0xFFCCCC, "Flesh Pink"),
    (0xFFD911, "Harvest Gold"),
    (0x095BA6, "Electric Blue"),
    (0xF0F970, "Lemon Yellow"),
    (0xE3F35B, "Fresh Green"),
    (0xFF9900, "Orange"),
    (0xFFF08D, "Cream Yellow"),
    (0xFFC8C8, "Applique"),
];

/// `EmbThreadPec.get_thread_set()`: element 0 is `None`.
pub fn get_pec_thread_set() -> Vec<Option<EmbThread>> {
    let mut set = Vec::with_capacity(PEC_THREADS.len() + 1);
    set.push(None);
    for (i, (color, description)) in PEC_THREADS.into_iter().enumerate() {
        set.push(Some(EmbThread {
            color,
            description: Some(description.to_string()),
            catalog_number: Some((i + 1).to_string()),
            details: None,
            brand: Some("Brother".to_string()),
            chart: Some("Brother".to_string()),
            weight: None,
        }));
    }
    set
}

/// The distinct threads of `threads` in the order CPython iterates
/// `set(threads)` (`EmbThread.__hash__` is the colour). The order decides
/// which of two similar colours gets the nearer palette entry, so it is
/// reproduced: `Objects/setobject.c`, open addressing with nine linear probes.
fn python_set_order(threads: &[EmbThread]) -> Vec<&EmbThread> {
    const LINEAR_PROBES: usize = 9;
    /// The slot holding an equal thread, or the empty slot where it would go.
    fn slot(table: &[Option<&EmbThread>], thread: &EmbThread) -> usize {
        let mask = table.len() - 1;
        let hash = (thread.color & 0xFF_FFFF) as usize;
        let (mut i, mut perturb) = (hash & mask, hash);
        loop {
            let probes = if i + LINEAR_PROBES <= mask { LINEAR_PROBES } else { 0 };
            for (j, entry) in table.iter().enumerate().skip(i).take(probes + 1) {
                if entry.is_none_or(|e| e == thread) {
                    return j;
                }
            }
            perturb >>= 5;
            i = (i * 5 + 1 + perturb) & mask;
        }
    }
    let mut table: Vec<Option<&EmbThread>> = vec![None; 8];
    let mut used = 0usize;
    for thread in threads {
        let i = slot(&table, thread);
        if table[i].is_some() {
            continue;
        }
        table[i] = Some(thread);
        used += 1;
        if used * 5 >= (table.len() - 1) * 3 {
            let min_used = if used > 50_000 { used * 2 } else { used * 4 };
            let mut size = 8;
            while size <= min_used {
                size <<= 1;
            }
            let old = std::mem::replace(&mut table, vec![None; size]);
            for t in old.into_iter().flatten() {
                let i = slot(&table, t);
                table[i] = Some(t);
            }
        }
    }
    table.into_iter().flatten().collect()
}

/// `build_unique_palette`: a palette index for every thread, giving different
/// threads different indices while the palette lasts.
pub fn build_unique_palette(mut thread_palette: Vec<Option<EmbThread>>, threadlist: &[EmbThread]) -> Vec<Option<usize>> {
    let mut chart: Vec<Option<EmbThread>> = vec![None; thread_palette.len()];
    for thread in python_set_order(threadlist) {
        let Some(index) = thread.find_nearest_color_index(&thread_palette) else {
            break; // no more threads remain in the palette
        };
        thread_palette[index] = None; // entries may not be reused
        chart[index] = Some(thread.clone());
    }
    threadlist.iter().map(|t| t.find_nearest_color_index(&chart)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_shape() {
        let set = get_thread_set();
        assert_eq!(set.len(), 79);
        assert!(set[0].is_none());
        assert_eq!(set[1].as_ref().unwrap().color, 0x000000);
        assert_eq!(set[78].as_ref().unwrap().description.as_deref(), Some("Bamboo"));
    }

    #[test]
    fn red_mean_rounds_half_to_even() {
        // (1 + 2) / 2 = 1.5 -> 2 ; (2 + 3) / 2 = 2.5 -> 2
        assert_eq!(color_distance_red_mean(1, 0, 0, 2, 0, 0), ((512 + 2) * 1) >> 8);
        assert_eq!(color_distance_red_mean(2, 0, 16, 3, 0, 0), (((512 + 2) * 1) >> 8) + (((767 - 2) * 256) >> 8));
    }
}
