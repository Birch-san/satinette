//! Decompressing the `.xz` files Ink/Stitch ships its fonts in. A small
//! decoder for exactly that: one stream, LZMA2 without other filters, written
//! from the .xz and LZMA specifications (both public domain). The archives'
//! checksums are not verified; a damaged font fails to parse instead.

/// The decompressed contents of an `.xz` file, or `None` when it cannot be read.
pub fn decompress(data: &[u8]) -> Option<Vec<u8>> {
    if data.get(..6)? != b"\xFD7zXZ\0" {
        return None;
    }
    let check_size = match data.get(7)? & 0x0F {
        0 => 0,
        n => 4usize << ((n - 1) / 3), // 1..3: 4 bytes, 4..6: 8, 7..9: 16, …
    };
    let mut at = 12;
    let mut out = Vec::new();
    loop {
        let start = at;
        let header_size = (*data.get(at)? as usize) * 4;
        if header_size == 0 {
            return Some(out); // the index follows the last block
        }
        let flags = *data.get(at + 1)?;
        if flags & 0x03 != 0 {
            return None; // more than one filter
        }
        at += 2;
        for bit in [0x40, 0x80] {
            if flags & bit != 0 {
                skip_varint(data, &mut at)?; // compressed / uncompressed size
            }
        }
        if data.get(at..at + 2)? != [0x21, 0x01] {
            return None; // not LZMA2
        }
        at = start + header_size + 4; // the header's size leaves out its CRC32
        lzma2(data, &mut at, &mut out)?;
        at = start + (at - start).next_multiple_of(4) + check_size;
    }
}

fn skip_varint(data: &[u8], at: &mut usize) -> Option<()> {
    while *data.get(*at)? & 0x80 != 0 {
        *at += 1;
    }
    *at += 1;
    Some(())
}

fn lzma2(data: &[u8], at: &mut usize, out: &mut Vec<u8>) -> Option<()> {
    let mut state: Option<Lzma> = None;
    let mut dictionary_start = out.len();
    loop {
        let control = *data.get(*at)?;
        *at += 1;
        let u16_at = |i: usize| Some(u16::from_be_bytes([*data.get(i)?, *data.get(i + 1)?]) as usize);
        match control {
            0 => return Some(()),
            1 | 2 => {
                if control == 1 {
                    dictionary_start = out.len();
                }
                let size = u16_at(*at)? + 1;
                *at += 2;
                out.extend_from_slice(data.get(*at..*at + size)?);
                *at += size;
            }
            0x80.. => {
                let unpacked = (((control & 0x1F) as usize) << 16) + u16_at(*at)? + 1;
                let packed = u16_at(*at + 2)? + 1;
                *at += 4;
                let reset = (control >> 5) & 3; // 1: state, 2: and properties, 3: and dictionary
                if reset == 3 {
                    dictionary_start = out.len();
                }
                if reset >= 2 {
                    state = Some(Lzma::new(*data.get(*at)?)?);
                    *at += 1;
                } else if reset == 1 {
                    state.as_mut()?.reset();
                }
                let end = out.len() + unpacked;
                state.as_mut()?.decode(data.get(*at..*at + packed)?, out, end, dictionary_start)?;
                *at += packed;
            }
            _ => return None,
        }
    }
}

struct RangeDecoder<'a> {
    input: std::slice::Iter<'a, u8>,
    range: u32,
    code: u32,
}

impl<'a> RangeDecoder<'a> {
    fn new(input: &'a [u8]) -> Option<Self> {
        let code = u32::from_be_bytes(input.get(1..5)?.try_into().ok()?);
        Some(RangeDecoder { input: input[5..].iter(), range: u32::MAX, code })
    }
    #[inline]
    fn normalize(&mut self) {
        if self.range < 1 << 24 {
            self.range <<= 8;
            // Past the end reads zeros; the output is then wrong, not unsafe.
            self.code = (self.code << 8) | self.input.next().copied().unwrap_or(0) as u32;
        }
    }
    #[inline]
    fn bit(&mut self, prob: &mut u16) -> usize {
        self.normalize();
        let bound = (self.range >> 11) * *prob as u32;
        if self.code < bound {
            self.range = bound;
            *prob += (2048 - *prob) >> 5;
            0
        } else {
            self.range -= bound;
            self.code -= bound;
            *prob -= *prob >> 5;
            1
        }
    }
    fn direct_bits(&mut self, count: u32) -> usize {
        let mut value = 0;
        for _ in 0..count {
            self.normalize();
            self.range >>= 1;
            let one = self.code >= self.range;
            if one {
                self.code -= self.range;
            }
            value = value << 1 | one as usize;
        }
        value
    }
    /// A `bits`-bit symbol, highest bit first.
    fn tree(&mut self, probs: &mut [u16], bits: u32) -> usize {
        let mut m = 1;
        for _ in 0..bits {
            m = m << 1 | self.bit(&mut probs[m]);
        }
        m - (1 << bits)
    }
    /// A `bits`-bit symbol, lowest bit first.
    fn reverse_tree(&mut self, probs: &mut [u16], bits: u32) -> usize {
        let (mut m, mut value) = (1, 0);
        for i in 0..bits {
            let bit = self.bit(&mut probs[m]);
            m = m << 1 | bit;
            value |= bit << i;
        }
        value
    }
}

const HALF: u16 = 1024;

struct LengthDecoder {
    choice: [u16; 2],
    low: [[u16; 8]; 16],
    mid: [[u16; 8]; 16],
    high: [u16; 256],
}

impl LengthDecoder {
    fn new() -> Self {
        LengthDecoder { choice: [HALF; 2], low: [[HALF; 8]; 16], mid: [[HALF; 8]; 16], high: [HALF; 256] }
    }
    fn decode(&mut self, rc: &mut RangeDecoder, pos_state: usize) -> usize {
        if rc.bit(&mut self.choice[0]) == 0 {
            2 + rc.tree(&mut self.low[pos_state], 3)
        } else if rc.bit(&mut self.choice[1]) == 0 {
            10 + rc.tree(&mut self.mid[pos_state], 3)
        } else {
            18 + rc.tree(&mut self.high, 8)
        }
    }
}

struct Lzma {
    lc: u32,
    lp: u32,
    pb: u32,
    state: usize,
    reps: [usize; 4],
    literal: Vec<[u16; 0x300]>,
    is_match: [[u16; 16]; 12],
    is_rep: [u16; 12],
    is_rep_g0: [u16; 12],
    is_rep_g1: [u16; 12],
    is_rep_g2: [u16; 12],
    is_rep0_long: [[u16; 16]; 12],
    slot: [[u16; 64]; 4],
    special: [[u16; 64]; 10],
    align: [u16; 16],
    len: LengthDecoder,
    rep_len: LengthDecoder,
}

impl Lzma {
    fn new(properties: u8) -> Option<Self> {
        let p = properties as u32;
        let (lc, lp, pb) = (p % 9, p / 9 % 5, p / 45);
        if pb > 4 || lc + lp > 4 {
            return None;
        }
        Some(Lzma {
            lc,
            lp,
            pb,
            state: 0,
            reps: [0; 4],
            literal: vec![[HALF; 0x300]; 1 << (lc + lp)],
            is_match: [[HALF; 16]; 12],
            is_rep: [HALF; 12],
            is_rep_g0: [HALF; 12],
            is_rep_g1: [HALF; 12],
            is_rep_g2: [HALF; 12],
            is_rep0_long: [[HALF; 16]; 12],
            slot: [[HALF; 64]; 4],
            special: [[HALF; 64]; 10],
            align: [HALF; 16],
            len: LengthDecoder::new(),
            rep_len: LengthDecoder::new(),
        })
    }

    fn reset(&mut self) {
        if let Some(fresh) = Lzma::new(((self.pb * 5 + self.lp) * 9 + self.lc) as u8) {
            *self = fresh;
        }
    }

    /// One LZMA2 chunk: decode until `out` is `end` long.
    fn decode(&mut self, input: &[u8], out: &mut Vec<u8>, end: usize, dictionary_start: usize) -> Option<()> {
        let mut rc = RangeDecoder::new(input)?;
        let rc = &mut rc;
        while out.len() < end {
            // Positions count from the dictionary reset.
            let position = out.len() - dictionary_start;
            let pos_state = position & ((1 << self.pb) - 1);
            let s = self.state;
            if rc.bit(&mut self.is_match[s][pos_state]) == 0 {
                let byte = self.literal(rc, out, position)?;
                out.push(byte);
                self.state = if s < 4 { 0 } else if s < 10 { s - 3 } else { s - 6 };
                continue;
            }
            let length;
            if rc.bit(&mut self.is_rep[s]) == 0 {
                length = self.len.decode(rc, pos_state);
                let distance = self.distance(rc, length);
                self.reps = [distance, self.reps[0], self.reps[1], self.reps[2]];
                self.state = if s < 7 { 7 } else { 10 };
            } else {
                if rc.bit(&mut self.is_rep_g0[s]) == 0 {
                    if rc.bit(&mut self.is_rep0_long[s][pos_state]) == 0 {
                        self.state = if s < 7 { 9 } else { 11 };
                        self.copy(out, 1, end, dictionary_start)?;
                        continue;
                    }
                } else {
                    let i = if rc.bit(&mut self.is_rep_g1[s]) == 0 {
                        1
                    } else {
                        2 + rc.bit(&mut self.is_rep_g2[s])
                    };
                    self.reps[..=i].rotate_right(1);
                }
                length = self.rep_len.decode(rc, pos_state);
                self.state = if s < 7 { 8 } else { 11 };
            }
            self.copy(out, length, end, dictionary_start)?;
        }
        Some(())
    }

    /// Repeat `length` bytes from the last distance (which is stored less one).
    fn copy(&self, out: &mut Vec<u8>, length: usize, end: usize, dictionary_start: usize) -> Option<()> {
        let from = out.len().checked_sub(self.reps[0].checked_add(1)?).filter(|f| *f >= dictionary_start)?;
        if out.len() + length > end {
            return None;
        }
        for i in from..from + length {
            out.push(out[i]);
        }
        Some(())
    }

    fn literal(&mut self, rc: &mut RangeDecoder, out: &[u8], position: usize) -> Option<u8> {
        let previous = if position > 0 { out[out.len() - 1] as usize } else { 0 };
        let context = ((position & ((1 << self.lp) - 1)) << self.lc) + (previous >> (8 - self.lc));
        let probs = &mut self.literal[context];
        let mut symbol = 1;
        if self.state >= 7 {
            let mut matched = *out.get(out.len().checked_sub(self.reps[0].checked_add(1)?)?)? as usize;
            while symbol < 0x100 {
                let match_bit = matched >> 7 & 1;
                matched <<= 1;
                let bit = rc.bit(&mut probs[((1 + match_bit) << 8) + symbol]);
                symbol = symbol << 1 | bit;
                if match_bit != bit {
                    break;
                }
            }
        }
        while symbol < 0x100 {
            symbol = symbol << 1 | rc.bit(&mut probs[symbol]);
        }
        Some(symbol as u8)
    }

    fn distance(&mut self, rc: &mut RangeDecoder, length: usize) -> usize {
        let slot = rc.tree(&mut self.slot[(length - 2).min(3)], 6);
        if slot < 4 {
            return slot;
        }
        let bits = (slot >> 1) as u32 - 1;
        let base = (2 | slot & 1) << bits;
        if slot < 14 {
            base + rc.reverse_tree(&mut self.special[slot - 4], bits)
        } else {
            let high = rc.direct_bits(bits - 4) << 4;
            base + high + rc.reverse_tree(&mut self.align, 4)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decompress;

    /// `lzma.compress(text, format=FORMAT_XZ)` of 200 lines "stitch N, N * N\n".
    #[test]
    fn reads_an_archive_made_by_xz() {
        let expected: String = (0..200).map(|n| format!("stitch {n}, {}\n", n * n)).collect();
        assert_eq!(decompress(include_bytes!("../../tests/fixtures/lines.xz")).as_deref(), Some(expected.as_bytes()));
    }

    #[test]
    fn damaged_archives_do_not_panic() {
        let good = include_bytes!("../../tests/fixtures/lines.xz");
        for i in 0..good.len() {
            let _ = decompress(&good[..i]);
            let mut bad = good.to_vec();
            bad[i] ^= 0x5A;
            let _ = decompress(&bad);
        }
    }
}
