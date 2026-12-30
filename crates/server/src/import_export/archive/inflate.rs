//! Bounded RFC 1951 reader for the old Python zipfile writer. Decode into a
//! caller-limited slice. No dictionary, streaming, gzip wrapper, or nested ZIP.
struct Bits<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl Bits<'_> {
    fn take(&mut self, n: usize) -> Option<usize> {
        let mut value = 0;
        for i in 0..n {
            let byte = *self.bytes.get(self.pos / 8)?;
            value |= usize::from((byte >> (self.pos % 8)) & 1) << i;
            self.pos += 1;
        }
        Some(value)
    }
}

// Canonical Huffman codes grouped by bit length and ordered by symbol.
struct Codes {
    counts: [usize; 16],
    symbols: Vec<usize>,
}
impl Codes {
    fn new(lengths: &[usize]) -> Option<Self> {
        let mut counts = [0; 16];
        let mut symbols = Vec::with_capacity(lengths.len());
        let mut available = 1usize;
        for (width, count) in counts.iter_mut().enumerate().skip(1) {
            for (symbol, &n) in lengths.iter().enumerate() {
                if n == width {
                    symbols.push(symbol);
                    *count += 1;
                }
            }
            available = (2 * available).checked_sub(*count)?;
        }
        if available != 0 && symbols.len() > 1 {
            return None;
        }
        Some(Self { counts, symbols })
    }
    fn read(&self, b: &mut Bits<'_>) -> Option<usize> {
        let (mut start, mut code) = (0, 0);
        for &n in &self.counts[1..] {
            code = code * 2 + b.take(1)?;
            if code < n {
                return self.symbols.get(start + code).copied();
            }
            start += n;
            code -= n;
        }
        None
    }
}
fn dynamic(b: &mut Bits<'_>) -> Option<(Codes, Codes)> {
    let literals = b.take(5)? + 257;
    let distances = b.take(5)? + 1;
    if literals > 286 || distances > 30 {
        return None;
    }
    let order = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut lengths = [0; 19];
    for &i in &order[..b.take(4)? + 4] {
        lengths[i] = b.take(3)?;
    }
    let alphabet = Codes::new(&lengths)?;
    let mut values = Vec::new();
    while values.len() < literals + distances {
        let (v, n) = match alphabet.read(b)? {
            v @ 0..=15 => (v, 1),
            16 => (*values.last()?, b.take(2)? + 3),
            17 => (0, b.take(3)? + 3),
            18 => (0, b.take(7)? + 11),
            _ => return None,
        };
        values.resize(values.len() + n, v);
    }
    if values.len() != literals + distances || values[256] == 0 {
        return None;
    }
    Some((
        Codes::new(&values[..literals])?,
        Codes::new(&values[literals..])?,
    ))
}

pub(super) fn decode(data: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut b = Bits {
        bytes: data,
        pos: 0,
    };
    let mut out = Vec::with_capacity(size);
    // Limit work even on long sequences of empty compressed blocks.
    for _ in 0..4096 {
        let last = b.take(1)? == 1;
        match b.take(2)? {
            0 => {
                let start = b.pos.div_ceil(8);
                let head = data.get(start..start + 4)?;
                let len = u16::from_le_bytes([head[0], head[1]]);
                if len != !u16::from_le_bytes([head[2], head[3]])
                    || out.len() + usize::from(len) > size
                {
                    return None;
                }
                let end = start + 4 + usize::from(len);
                out.extend(data.get(start + 4..end)?);
                b.pos = end * 8;
            }
            kind @ (1 | 2) => {
                let (symbols, offsets) = if kind == 1 {
                    let mut lengths = [8; 288];
                    lengths[144..256].fill(9);
                    lengths[256..280].fill(7);
                    (Codes::new(&lengths)?, Codes::new(&[5; 32])?)
                } else {
                    dynamic(&mut b)?
                };
                loop {
                    match symbols.read(&mut b)? {
                        v @ 0..=255 if out.len() < size => out.push(v as u8),
                        256 => break,
                        v @ 257..=285 => {
                            const LENGTH: [usize; 29] = [
                                3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43,
                                51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
                            ];
                            let i = v - 257;
                            let n = LENGTH[i]
                                + b.take(if i == 28 {
                                    0
                                } else {
                                    (i / 4).saturating_sub(1)
                                })?;
                            let d = offsets.read(&mut b)?;
                            if d >= 30 || out.len() + n > size {
                                return None;
                            }
                            let width = (d / 2).saturating_sub(1);
                            let distance = if d < 4 {
                                d + 1
                            } else {
                                ((2 + d % 2) << width) + 1 + b.take(width)?
                            };
                            let start = out.len().checked_sub(distance)?;
                            for j in 0..n {
                                out.push(out[start + j]);
                            }
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
        if last {
            return (out.len() == size && b.pos.div_ceil(8) == data.len()).then_some(out);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::decode;
    #[test]
    fn raw_blocks_and_declared_lengths() {
        let raw = [1, 3, 0, 252, 255, b'a', b'b', b'c'];
        assert_eq!(decode(&raw, 3).unwrap(), b"abc");
        // The fixed-code form of the same text.
        let fixed = [0x4b, 0x4c, 0x4a, 0x06, 0x00];
        assert_eq!(decode(&fixed, 3).unwrap(), b"abc");
        for bytes in [&raw[..], &fixed[..]] {
            assert!(decode(bytes, 2).is_none());
            assert!(decode(bytes, 4).is_none());
            for length in 0..bytes.len() {
                assert!(decode(&bytes[..length], 3).is_none());
            }
        }
    }
}
