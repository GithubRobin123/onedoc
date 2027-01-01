//! DEFLATE decompression (RFC 1951).
//!
//! Plan reference: §12.5 / §12.6 / §12.7 — every OOXML format (DOCX, XLSX,
//! PPTX) and every ODF format is a ZIP archive, and ZIP entries are DEFLATE.
//! Without this, none of them can be opened at all.
//!
//! Hand-written because `flate2`, `miniz_oxide` and `zip` are all unreachable:
//! crates.io is firewall-blocked on the development network (see README,
//! "Known network blocker"). It also means no C dependency and no `unsafe`,
//! which for a decompressor fed untrusted archives is a genuine win (§14.1) —
//! historically, zlib and its forks are a steady source of CVEs.
//!
//! ## Guarantees
//!
//! - **No `unsafe`.** Enforced by `#![forbid(unsafe_code)]` on the crate.
//! - **Bounded output.** Callers pass a cap, so a 42 KB archive cannot be
//!   inflated into 4.5 PB of RAM (§14.1, and see [`super::limits`]).
//! - **No panics on malformed input.** Every index is checked and every
//!   error path returns `Err`. This is the module most exposed to hostile
//!   bytes, so that property is tested directly.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InflateError {
    /// Ran out of input mid-stream.
    UnexpectedEnd,
    /// A reserved or unknown block type.
    BadBlockType,
    /// A stored block whose LEN and NLEN disagree.
    BadStoredLength,
    /// Huffman code lengths that do not form a valid prefix code.
    BadHuffmanTable,
    /// A symbol no code maps to.
    BadSymbol,
    /// A back-reference pointing before the start of the output.
    BadDistance { distance: usize, have: usize },
    /// Output would exceed the caller's cap.
    OutputTooLarge { cap: usize },
}

impl fmt::Display for InflateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InflateError::UnexpectedEnd => write!(f, "compressed data ended unexpectedly"),
            InflateError::BadBlockType => write!(f, "invalid deflate block type"),
            InflateError::BadStoredLength => write!(f, "stored block length check failed"),
            InflateError::BadHuffmanTable => write!(f, "invalid Huffman code lengths"),
            InflateError::BadSymbol => write!(f, "undecodable Huffman symbol"),
            InflateError::BadDistance { distance, have } => write!(
                f,
                "back-reference of {distance} bytes with only {have} bytes of output"
            ),
            InflateError::OutputTooLarge { cap } => {
                write!(f, "decompressed output would exceed {cap} bytes")
            }
        }
    }
}

impl std::error::Error for InflateError {}

type Result<T> = std::result::Result<T, InflateError>;

/// LSB-first bit reader, which is the order DEFLATE uses.
struct BitReader<'a> {
    data: &'a [u8],
    /// Byte position of the next byte to load.
    pos: usize,
    /// Bit accumulator, low bits consumed first.
    bits: u64,
    /// How many valid bits are in `bits`.
    count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bits: 0,
            count: 0,
        }
    }

    /// Ensure at least `n` bits are buffered. Missing bytes past the end are
    /// *not* faked: `need` reports the shortfall so callers can error.
    fn fill(&mut self, n: u32) {
        while self.count < n && self.pos < self.data.len() {
            self.bits |= (self.data[self.pos] as u64) << self.count;
            self.pos += 1;
            self.count += 8;
        }
    }

    fn take(&mut self, n: u32) -> Result<u32> {
        debug_assert!(n <= 32);
        if n == 0 {
            return Ok(0);
        }
        self.fill(n);
        if self.count < n {
            return Err(InflateError::UnexpectedEnd);
        }
        let mask = if n == 32 {
            u32::MAX as u64
        } else {
            (1u64 << n) - 1
        };
        let v = (self.bits & mask) as u32;
        self.bits >>= n;
        self.count -= n;
        Ok(v)
    }

    /// Peek without consuming. Returns fewer meaningful bits near the end,
    /// which is fine: the Huffman decoder validates what it actually uses.
    fn peek(&mut self, n: u32) -> u32 {
        self.fill(n);
        let mask = if n >= 32 {
            u32::MAX as u64
        } else {
            (1u64 << n) - 1
        };
        (self.bits & mask) as u32
    }

    /// Consume `n` bits, erroring when the input does not actually contain
    /// them.
    ///
    /// This check is load-bearing. `peek` zero-pads past end-of-input, so
    /// without it a truncated stream can decode a spurious end-of-block
    /// symbol out of the padding and return **partial data as success** — a
    /// corrupt DOCX would appear to open fine with content silently missing.
    /// Refusing here turns that into a visible error.
    fn consume(&mut self, n: u32) -> Result<()> {
        if self.count < n {
            return Err(InflateError::UnexpectedEnd);
        }
        self.bits >>= n;
        self.count -= n;
        Ok(())
    }

    /// Discard buffered bits back to a byte boundary (used by stored blocks).
    fn align(&mut self) {
        let drop = self.count % 8;
        self.bits >>= drop;
        self.count -= drop;
    }

    /// Read whole bytes, preferring the bit buffer then the raw slice.
    fn read_bytes(&mut self, out: &mut Vec<u8>, n: usize) -> Result<()> {
        for _ in 0..n {
            if self.count >= 8 {
                out.push((self.bits & 0xFF) as u8);
                self.bits >>= 8;
                self.count -= 8;
            } else if self.pos < self.data.len() {
                out.push(self.data[self.pos]);
                self.pos += 1;
            } else {
                return Err(InflateError::UnexpectedEnd);
            }
        }
        Ok(())
    }
}

/// Canonical Huffman decoder, built from code lengths per RFC 1951 §3.2.2.
///
/// Uses the counts/offsets formulation rather than a lookup table: it is
/// slower per symbol but far easier to verify correct, and profiling says
/// OOXML parts are small enough that XML parsing dominates anyway.
struct Huffman {
    /// counts[len] = number of codes of that bit length.
    counts: [u16; 16],
    /// Symbols ordered by code length, then by symbol value.
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l as usize >= 16 {
                return Err(InflateError::BadHuffmanTable);
            }
            counts[l as usize] += 1;
        }
        // Length 0 means "unused", not a code.
        counts[0] = 0;

        // Check the code is neither over- nor under-subscribed. An
        // over-subscribed table is malformed; a single-symbol table is
        // under-subscribed but legal and appears in real archives.
        let mut left: i32 = 1;
        for &count in counts.iter().skip(1) {
            left <<= 1;
            left -= count as i32;
            if left < 0 {
                return Err(InflateError::BadHuffmanTable);
            }
        }

        let mut offsets = [0u16; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + counts[len];
        }

        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                let idx = offsets[l as usize] as usize;
                if idx >= symbols.len() {
                    return Err(InflateError::BadHuffmanTable);
                }
                symbols[idx] = sym as u16;
                offsets[l as usize] += 1;
            }
        }

        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16> {
        // Walk lengths 1..15, accumulating the code MSB-first as RFC 1951
        // specifies, while the bit stream delivers LSB-first.
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        let peeked = reader.peek(15);

        for len in 1..16u32 {
            code |= ((peeked >> (len - 1)) & 1) as i32;
            let count = self.counts[len as usize] as i32;
            if code - first < count {
                reader.consume(len)?;
                let idx = (index + (code - first)) as usize;
                return self
                    .symbols
                    .get(idx)
                    .copied()
                    .ok_or(InflateError::BadSymbol);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::BadSymbol)
    }
}

// RFC 1951 §3.2.5 length and distance tables.
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// Order in which code-length code lengths appear in a dynamic block.
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn fixed_tables() -> Result<(Huffman, Huffman)> {
    // RFC 1951 §3.2.6.
    let mut lit = [0u8; 288];
    for (i, l) in lit.iter_mut().enumerate() {
        *l = match i {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let dist = [5u8; 30];
    Ok((Huffman::new(&lit)?, Huffman::new(&dist)?))
}

/// Decompress a raw DEFLATE stream, refusing to exceed `max_output` bytes.
pub fn inflate(data: &[u8], max_output: usize) -> Result<Vec<u8>> {
    let mut reader = BitReader::new(data);
    let mut out: Vec<u8> = Vec::new();

    loop {
        let last = reader.take(1)? == 1;
        let block_type = reader.take(2)?;

        match block_type {
            0 => {
                // Stored: byte-aligned, LEN then its one's complement.
                reader.align();
                let len = reader.take(16)? as usize;
                let nlen = reader.take(16)? as usize;
                if len != (!nlen & 0xFFFF) {
                    return Err(InflateError::BadStoredLength);
                }
                if out.len() + len > max_output {
                    return Err(InflateError::OutputTooLarge { cap: max_output });
                }
                reader.read_bytes(&mut out, len)?;
            }
            1 | 2 => {
                let (lit, dist) = if block_type == 1 {
                    fixed_tables()?
                } else {
                    read_dynamic_tables(&mut reader)?
                };
                inflate_block(&mut reader, &lit, &dist, &mut out, max_output)?;
            }
            _ => return Err(InflateError::BadBlockType),
        }

        if last {
            break;
        }
    }
    Ok(out)
}

fn read_dynamic_tables(reader: &mut BitReader<'_>) -> Result<(Huffman, Huffman)> {
    let hlit = reader.take(5)? as usize + 257;
    let hdist = reader.take(5)? as usize + 1;
    let hclen = reader.take(4)? as usize + 4;

    if hlit > 288 || hdist > 32 {
        return Err(InflateError::BadHuffmanTable);
    }

    let mut code_lengths = [0u8; 19];
    for i in 0..hclen {
        code_lengths[CODE_LENGTH_ORDER[i]] = reader.take(3)? as u8;
    }
    let code_huff = Huffman::new(&code_lengths)?;

    // Decode the combined literal+distance length list, which uses repeat
    // codes 16/17/18.
    let total = hlit + hdist;
    let mut lengths = vec![0u8; total];
    let mut i = 0usize;
    while i < total {
        let sym = code_huff.decode(reader)?;
        match sym {
            0..=15 => {
                lengths[i] = sym as u8;
                i += 1;
            }
            16 => {
                // Repeat the previous length 3..6 times.
                if i == 0 {
                    return Err(InflateError::BadHuffmanTable);
                }
                let prev = lengths[i - 1];
                let repeat = 3 + reader.take(2)? as usize;
                if i + repeat > total {
                    return Err(InflateError::BadHuffmanTable);
                }
                for _ in 0..repeat {
                    lengths[i] = prev;
                    i += 1;
                }
            }
            17 => {
                let repeat = 3 + reader.take(3)? as usize;
                if i + repeat > total {
                    return Err(InflateError::BadHuffmanTable);
                }
                i += repeat; // already zero
            }
            18 => {
                let repeat = 11 + reader.take(7)? as usize;
                if i + repeat > total {
                    return Err(InflateError::BadHuffmanTable);
                }
                i += repeat;
            }
            _ => return Err(InflateError::BadHuffmanTable),
        }
    }

    let lit = Huffman::new(&lengths[..hlit])?;
    let dist = Huffman::new(&lengths[hlit..])?;
    Ok((lit, dist))
}

fn inflate_block(
    reader: &mut BitReader<'_>,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
    max_output: usize,
) -> Result<()> {
    loop {
        let sym = lit.decode(reader)?;
        match sym {
            0..=255 => {
                if out.len() + 1 > max_output {
                    return Err(InflateError::OutputTooLarge { cap: max_output });
                }
                out.push(sym as u8);
            }
            256 => return Ok(()), // end of block
            257..=285 => {
                let idx = (sym - 257) as usize;
                let length =
                    LENGTH_BASE[idx] as usize + reader.take(LENGTH_EXTRA[idx] as u32)? as usize;

                let dsym = dist.decode(reader)? as usize;
                if dsym >= DIST_BASE.len() {
                    return Err(InflateError::BadSymbol);
                }
                let distance =
                    DIST_BASE[dsym] as usize + reader.take(DIST_EXTRA[dsym] as u32)? as usize;

                if distance == 0 || distance > out.len() {
                    return Err(InflateError::BadDistance {
                        distance,
                        have: out.len(),
                    });
                }
                if out.len() + length > max_output {
                    return Err(InflateError::OutputTooLarge { cap: max_output });
                }

                // Copy byte by byte: overlapping copies are legal and common
                // (that is how DEFLATE encodes runs), so a bulk copy would be
                // wrong here.
                let start = out.len() - distance;
                for k in 0..length {
                    let b = out[start + k];
                    out.push(b);
                }
            }
            _ => return Err(InflateError::BadSymbol),
        }
    }
}

/// Decompress a zlib stream (RFC 1950): a 2-byte header, deflate data, then an
/// Adler-32 checksum. ZIP uses raw deflate, but PDF streams use zlib, so both
/// entry points live here.
pub fn inflate_zlib(data: &[u8], max_output: usize) -> Result<Vec<u8>> {
    if data.len() < 2 {
        return Err(InflateError::UnexpectedEnd);
    }
    let cmf = data[0];
    let flg = data[1];
    // Compression method must be 8 (deflate) and the header checksum must hold.
    if cmf & 0x0F != 8 || ((cmf as u16) << 8 | flg as u16) % 31 != 0 {
        return Err(InflateError::BadBlockType);
    }
    // FDICT set means a preset dictionary follows; we do not support that and
    // it never appears in ZIP or PDF.
    let start = if flg & 0x20 != 0 { 6 } else { 2 };
    if data.len() < start {
        return Err(InflateError::UnexpectedEnd);
    }
    inflate(&data[start..], max_output)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stored (uncompressed) deflate block, which is simple enough to build
    /// by hand and therefore a good first check of the bit reader.
    fn stored_block(payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.push(0x01); // BFINAL=1, BTYPE=00
        let len = payload.len() as u16;
        v.extend_from_slice(&len.to_le_bytes());
        v.extend_from_slice(&(!len).to_le_bytes());
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn inflates_a_stored_block() {
        let data = stored_block(b"hello world");
        assert_eq!(inflate(&data, 1024).unwrap(), b"hello world");
    }

    #[test]
    fn inflates_an_empty_stored_block() {
        assert_eq!(inflate(&stored_block(b""), 1024).unwrap(), b"");
    }

    #[test]
    fn rejects_a_stored_block_with_a_bad_length_check() {
        let mut data = stored_block(b"abc");
        data[3] ^= 0xFF; // corrupt NLEN
        assert_eq!(inflate(&data, 1024), Err(InflateError::BadStoredLength));
    }

    #[test]
    fn rejects_a_reserved_block_type() {
        // BFINAL=1, BTYPE=11 (reserved)
        assert_eq!(inflate(&[0x07], 1024), Err(InflateError::BadBlockType));
    }

    #[test]
    fn empty_input_is_an_error_not_a_panic() {
        assert_eq!(inflate(&[], 1024), Err(InflateError::UnexpectedEnd));
    }

    #[test]
    fn truncated_stored_block_errors() {
        let mut data = stored_block(b"hello world");
        data.truncate(7);
        assert!(inflate(&data, 1024).is_err());
    }

    #[test]
    fn output_cap_is_enforced() {
        let data = stored_block(&[b'x'; 100]);
        assert_eq!(
            inflate(&data, 50),
            Err(InflateError::OutputTooLarge { cap: 50 })
        );
    }

    #[test]
    fn huffman_rejects_an_oversubscribed_table() {
        // Three codes of length 1 cannot form a prefix code.
        assert!(Huffman::new(&[1, 1, 1]).is_err());
    }

    #[test]
    fn huffman_accepts_a_valid_table() {
        // Lengths 1,2,3,3 is the canonical valid example.
        assert!(Huffman::new(&[1, 2, 3, 3]).is_ok());
    }

    #[test]
    fn zlib_header_is_validated() {
        // 0x78 0x01 is a valid zlib header; the deflate payload follows.
        let mut z = vec![0x78, 0x01];
        z.extend_from_slice(&stored_block(b"zlib works"));
        assert_eq!(inflate_zlib(&z, 1024).unwrap(), b"zlib works");

        // A wrong compression method must be rejected.
        let mut bad = vec![0x79, 0x01];
        bad.extend_from_slice(&stored_block(b"x"));
        assert!(inflate_zlib(&bad, 1024).is_err());
    }

    #[test]
    fn zlib_rejects_a_bad_header_checksum() {
        let mut z = vec![0x78, 0x00]; // 0x7800 % 31 != 0
        z.extend_from_slice(&stored_block(b"x"));
        assert!(inflate_zlib(&z, 1024).is_err());
    }

    /// Fuzz-lite: every prefix of a valid stream, and a sweep of random-ish
    /// bytes, must return rather than panic. This module is the one most
    /// exposed to hostile input, so that property is asserted directly
    /// rather than assumed.
    #[test]
    fn malformed_input_never_panics() {
        let valid = stored_block(b"the quick brown fox jumps over the lazy dog");
        for n in 0..=valid.len() {
            let _ = inflate(&valid[..n], 4096);
        }

        // Deterministic pseudo-random bytes: a tiny LCG, so the case set is
        // reproducible rather than flaky.
        let mut state: u32 = 0x1234_5678;
        for _ in 0..400 {
            let len = (state as usize % 64) + 1;
            let mut buf = Vec::with_capacity(len);
            for _ in 0..len {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                buf.push((state >> 16) as u8);
            }
            let _ = inflate(&buf, 65_536);
            let _ = inflate_zlib(&buf, 65_536);
        }
    }
}

#[cfg(test)]
mod real_data_tests {
    use super::*;

    /// Decode a hex string into bytes. Test-only helper.
    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("valid hex"))
            .collect()
    }

    // These streams were produced by .NET's DeflateStream at Optimal level —
    // a real, independent encoder. Round-tripping a hand-written inflater
    // against synthetic input only proves it agrees with itself; these prove
    // it agrees with a production encoder, which is the property that matters
    // for opening real DOCX and XLSX files.

    #[test]
    fn inflates_real_fixed_huffman_output() {
        // "hello world" — short enough that the encoder chose fixed Huffman.
        let compressed = hex("cb48cdc9c95728cf2fca490100");
        assert_eq!(inflate(&compressed, 4096).unwrap(), b"hello world");
    }

    #[test]
    fn inflates_real_dynamic_huffman_with_long_backreferences() {
        // 5000 bytes of 'A' compressed to 23. This exercises dynamic Huffman
        // tables *and* deeply overlapping back-references, which is where a
        // bulk-copy implementation would silently produce wrong output.
        let compressed = hex("edc13101000000c2a06ceb5fca147e4001000000006f03");
        let out = inflate(&compressed, 1 << 20).unwrap();
        assert_eq!(out.len(), 5000);
        assert!(out.iter().all(|&b| b == b'A'), "every byte should be 'A'");
    }

    #[test]
    fn inflates_real_xml_the_shape_ooxml_actually_uses() {
        // Repeated WordprocessingML, i.e. the exact content profile of
        // word/document.xml: 1212 bytes down to 81.
        let compressed = hex(
            "b3b1afc8cd51284b2d2acecccfb35532d43350b2b7b329b74ac94f2ecd4dcd2b01b193f2532a417401\
             8828021125761ea93939f936fa2026882c0293056012a25c1fd98c514b462d19b564d412ea5a0200",
        );
        let out = inflate(&compressed, 1 << 20).unwrap();
        let text = String::from_utf8(out).expect("valid UTF-8");
        assert_eq!(text.len(), 1212);
        assert!(text.starts_with("<?xml version=\"1.0\"?>"));
        assert!(text.contains("<w:t>Hello</w:t>"));
        assert_eq!(text.matches("<w:p>").count(), 12);
    }

    #[test]
    fn real_streams_still_respect_the_output_cap() {
        let compressed = hex("edc13101000000c2a06ceb5fca147e4001000000006f03");
        assert_eq!(
            inflate(&compressed, 100),
            Err(InflateError::OutputTooLarge { cap: 100 })
        );
    }

    #[test]
    fn truncating_a_real_stream_errors_rather_than_corrupting() {
        let compressed = hex("b3b1afc8cd51284b2d2acecccfb35532d43350b2b7b329b74ac94f2ecd4dcd2b01");
        // A prefix of a valid dynamic-Huffman stream: must fail cleanly, and
        // must not return a plausible-looking partial result silently.
        match inflate(&compressed, 1 << 20) {
            Err(_) => {}
            Ok(v) => panic!("expected an error, got {} bytes", v.len()),
        }
    }
}
