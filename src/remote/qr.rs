//! Pure-Rust ISO/IEC 18004 QR Code encoder (Byte mode, Error Correction Level M, Versions 1..=10).

/// Rendered QR code matrix in row-major order (`y * size + x`).
#[derive(Debug, Clone)]
pub struct QrCode {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrCode {
    /// Returns `true` if the module at `(x, y)` is dark, or `false` if light or out of bounds.
    pub fn get(&self, x: usize, y: usize) -> bool {
        if x < self.size && y < self.size {
            self.modules[y * self.size + x]
        } else {
            false
        }
    }
}

/// Version parameters for Error Correction Level M (ISO/IEC 18004 Table 9).
#[derive(Clone, Copy)]
struct VersionSpec {
    version: usize,
    total_codewords: usize,
    ec_per_block: usize,
    g1_blocks: usize,
    g1_data: usize,
    g2_blocks: usize,
    g2_data: usize,
    align_coords: &'static [usize],
}

impl VersionSpec {
    const fn data_codewords(&self) -> usize {
        self.g1_blocks * self.g1_data + self.g2_blocks * self.g2_data
    }

    const fn char_count_bits(&self) -> usize {
        if self.version <= 9 { 8 } else { 16 }
    }

    const fn max_bytes(&self) -> usize {
        (self.data_codewords() * 8 - (4 + self.char_count_bits())) / 8
    }
}

const VERSIONS_M: [VersionSpec; 10] = [
    VersionSpec { version: 1,  total_codewords: 26,  ec_per_block: 10, g1_blocks: 1, g1_data: 16, g2_blocks: 0, g2_data: 0,  align_coords: &[] },
    VersionSpec { version: 2,  total_codewords: 44,  ec_per_block: 16, g1_blocks: 1, g1_data: 28, g2_blocks: 0, g2_data: 0,  align_coords: &[6, 18] },
    VersionSpec { version: 3,  total_codewords: 70,  ec_per_block: 26, g1_blocks: 1, g1_data: 44, g2_blocks: 0, g2_data: 0,  align_coords: &[6, 22] },
    VersionSpec { version: 4,  total_codewords: 100, ec_per_block: 18, g1_blocks: 2, g1_data: 32, g2_blocks: 0, g2_data: 0,  align_coords: &[6, 26] },
    VersionSpec { version: 5,  total_codewords: 134, ec_per_block: 24, g1_blocks: 2, g1_data: 43, g2_blocks: 0, g2_data: 0,  align_coords: &[6, 30] },
    VersionSpec { version: 6,  total_codewords: 172, ec_per_block: 16, g1_blocks: 4, g1_data: 27, g2_blocks: 0, g2_data: 0,  align_coords: &[6, 34] },
    VersionSpec { version: 7,  total_codewords: 196, ec_per_block: 18, g1_blocks: 4, g1_data: 31, g2_blocks: 0, g2_data: 0,  align_coords: &[6, 22, 38] },
    VersionSpec { version: 8,  total_codewords: 242, ec_per_block: 22, g1_blocks: 2, g1_data: 38, g2_blocks: 2, g2_data: 39, align_coords: &[6, 24, 42] },
    VersionSpec { version: 9,  total_codewords: 292, ec_per_block: 22, g1_blocks: 3, g1_data: 36, g2_blocks: 2, g2_data: 37, align_coords: &[6, 26, 46] },
    VersionSpec { version: 10, total_codewords: 346, ec_per_block: 26, g1_blocks: 4, g1_data: 43, g2_blocks: 1, g2_data: 44, align_coords: &[6, 28, 50] },
];

/// Encodes `data` in Byte mode with Error Correction Level M (versions 1..=10, up to 213 bytes).
pub fn encode(data: &[u8]) -> Option<QrCode> {
    let spec = VERSIONS_M.iter().find(|v| data.len() <= v.max_bytes())?;
    let size = 17 + 4 * spec.version;

    // 1. Encode data bitstream in Byte mode (`0100`).
    let data_codewords = encode_data_codewords(data, spec);

    // 2. Split into blocks, compute Reed-Solomon EC codewords, and interleave.
    let all_codewords = interleave_blocks(&data_codewords, spec);

    // 3. Build function patterns and reserve format/version areas.
    let mut modules = vec![false; size * size];
    let mut is_func = vec![false; size * size];
    place_function_patterns(&mut modules, &mut is_func, size, spec);

    // 4. Place data + EC codewords in zigzag order.
    place_codewords(&mut modules, &is_func, size, &all_codewords);

    // 5. Evaluate masks 0..8 and pick the one with the lowest penalty score.
    let mut best_modules = Vec::new();
    let mut best_penalty = u32::MAX;

    for mask in 0..8u8 {
        let mut candidate = modules.clone();
        apply_mask(&mut candidate, &is_func, size, mask);
        write_format_info(&mut candidate, size, mask);
        let penalty = evaluate_penalty(&candidate, size);
        if penalty < best_penalty {
            best_penalty = penalty;
            best_modules = candidate;
        }
    }

    Some(QrCode { size, modules: best_modules })
}

struct BitWriter {
    bytes: Vec<u8>,
    bit_len: usize,
}

impl BitWriter {
    fn new(capacity_bytes: usize) -> Self {
        Self { bytes: Vec::with_capacity(capacity_bytes), bit_len: 0 }
    }

    fn push_bits(&mut self, value: u32, count: usize) {
        for i in (0..count).rev() {
            if self.bit_len.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if ((value >> i) & 1) != 0 {
                let idx = self.bit_len / 8;
                let shift = 7 - (self.bit_len % 8);
                self.bytes[idx] |= 1 << shift;
            }
            self.bit_len += 1;
        }
    }
}

fn encode_data_codewords(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let total_data_cw = spec.data_codewords();
    let total_data_bits = total_data_cw * 8;
    let mut bw = BitWriter::new(total_data_cw);

    // Byte mode indicator `0100`
    bw.push_bits(0b0100, 4);
    bw.push_bits(data.len() as u32, spec.char_count_bits());
    for &b in data {
        bw.push_bits(b as u32, 8);
    }

    // Terminator (up to 4 zero bits)
    let rem_bits = total_data_bits - bw.bit_len;
    bw.push_bits(0, rem_bits.min(4));

    // Pad to byte boundary
    while !bw.bit_len.is_multiple_of(8) {
        bw.push_bits(0, 1);
    }

    // Pad remaining codewords with alternating 0xEC, 0x11
    let mut pad_idx = 0;
    while bw.bytes.len() < total_data_cw {
        bw.bytes.push(if pad_idx % 2 == 0 { 0xEC } else { 0x11 });
        pad_idx += 1;
    }

    bw.bytes
}

/// Multiplies two elements in GF(256) with primitive polynomial `0x11d`.
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    while b != 0 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1d;
        }
        b >>= 1;
    }
    res
}

/// Builds the Reed-Solomon generator polynomial of degree `ec_len` with roots `2^0..2^(ec_len-1)`.
fn rs_generator(ec_len: usize) -> Vec<u8> {
    let mut gen = vec![0u8; ec_len + 1];
    gen[0] = 1;
    let mut root = 1u8; // alpha^0
    for i in 0..ec_len {
        // Multiply current polynomial (in descending powers of x: gen[0]*x^i + ... + gen[i]) by (x + root)
        for j in (1..=i + 1).rev() {
            gen[j] ^= gf_mul(gen[j - 1], root);
        }
        root = gf_mul(root, 2);
    }
    gen
}

fn rs_remainder(data: &[u8], gen: &[u8], ec_len: usize) -> Vec<u8> {
    let mut rem = vec![0u8; ec_len];
    for &b in data {
        let factor = b ^ rem[0];
        rem.copy_within(1..ec_len, 0);
        rem[ec_len - 1] = 0;
        for j in 0..ec_len {
            rem[j] ^= gf_mul(gen[j + 1], factor);
        }
    }
    rem
}

fn interleave_blocks(data_cw: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let gen = rs_generator(spec.ec_per_block);
    let total_blocks = spec.g1_blocks + spec.g2_blocks;
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(total_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(total_blocks);

    let mut offset = 0;
    for _ in 0..spec.g1_blocks {
        let slice = &data_cw[offset..offset + spec.g1_data];
        offset += spec.g1_data;
        data_blocks.push(slice);
        ec_blocks.push(rs_remainder(slice, &gen, spec.ec_per_block));
    }
    for _ in 0..spec.g2_blocks {
        let slice = &data_cw[offset..offset + spec.g2_data];
        offset += spec.g2_data;
        data_blocks.push(slice);
        ec_blocks.push(rs_remainder(slice, &gen, spec.ec_per_block));
    }

    let mut out = Vec::with_capacity(spec.total_codewords);
    let max_data = spec.g1_data.max(spec.g2_data);
    for i in 0..max_data {
        for blk in &data_blocks {
            if i < blk.len() {
                out.push(blk[i]);
            }
        }
    }
    for i in 0..spec.ec_per_block {
        for ec in &ec_blocks {
            out.push(ec[i]);
        }
    }
    out
}

fn set_func(modules: &mut [bool], is_func: &mut [bool], size: usize, x: usize, y: usize, dark: bool) {
    let idx = y * size + x;
    modules[idx] = dark;
    is_func[idx] = true;
}

fn place_finder(modules: &mut [bool], is_func: &mut [bool], size: usize, ox: usize, oy: usize) {
    // 7x7 finder plus 1-module white separator clipped to matrix bounds
    let x_start = ox.saturating_sub(1);
    let y_start = oy.saturating_sub(1);
    let x_end = (ox + 7).min(size - 1);
    let y_end = (oy + 7).min(size - 1);

    for y in y_start..=y_end {
        for x in x_start..=x_end {
            let dx = x as isize - ox as isize;
            let dy = y as isize - oy as isize;
            let in_finder = (0..7).contains(&dx) && (0..7).contains(&dy);
            let dark = if !in_finder {
                false // separator
            } else {
                let cx = dx - 3;
                let cy = dy - 3;
                let dist = cx.abs().max(cy.abs());
                dist == 3 || dist <= 1
            };
            set_func(modules, is_func, size, x, y, dark);
        }
    }
}

fn place_alignment(modules: &mut [bool], is_func: &mut [bool], size: usize, cx: usize, cy: usize) {
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let x = (cx as isize + dx) as usize;
            let y = (cy as isize + dy) as usize;
            let dark = dx.abs().max(dy.abs()) != 1;
            set_func(modules, is_func, size, x, y, dark);
        }
    }
}

fn bch_version_info(version: usize) -> u32 {
    let mut d = (version as u32) << 12;
    let gen: u32 = 0x1F25;
    for bit in (12..=17).rev() {
        if ((d >> bit) & 1) != 0 {
            d ^= gen << (bit - 12);
        }
    }
    ((version as u32) << 12) | d
}

fn bch_format_info(mask: u8) -> u16 {
    // EC level M = 0b00 (top two bits are zero)
    let data = mask as u16 & 0b111;
    let mut d = data << 10;
    let gen: u16 = 0x537;
    for bit in (10..=14).rev() {
        if ((d >> bit) & 1) != 0 {
            d ^= gen << (bit - 10);
        }
    }
    ((data << 10) | d) ^ 0x5412
}

fn place_function_patterns(modules: &mut [bool], is_func: &mut [bool], size: usize, spec: &VersionSpec) {
    // Finder patterns + separators at the 3 corners
    place_finder(modules, is_func, size, 0, 0);
    place_finder(modules, is_func, size, size - 7, 0);
    place_finder(modules, is_func, size, 0, size - 7);

    // Timing patterns
    for i in 8..(size - 8) {
        let dark = i % 2 == 0;
        set_func(modules, is_func, size, i, 6, dark);
        set_func(modules, is_func, size, 6, i, dark);
    }

    // Alignment patterns (versions 2..=10)
    for &cy in spec.align_coords {
        for &cx in spec.align_coords {
            let overlaps_tl = cx <= 8 && cy <= 8;
            let overlaps_tr = cx >= size - 8 && cy <= 8;
            let overlaps_bl = cx <= 8 && cy >= size - 8;
            if !overlaps_tl && !overlaps_tr && !overlaps_bl {
                place_alignment(modules, is_func, size, cx, cy);
            }
        }
    }

    // Dark module
    set_func(modules, is_func, size, 8, size - 8, true);

    // Reserve format information areas (filled later per mask)
    for i in 0..9 {
        if i != 6 {
            set_func(modules, is_func, size, 8, i, false);
            set_func(modules, is_func, size, i, 8, false);
        }
    }
    for i in 0..7 {
        set_func(modules, is_func, size, 8, size - 1 - i, false);
    }
    for i in 0..8 {
        set_func(modules, is_func, size, size - 8 + i, 8, false);
    }

    // 18-bit BCH version information (versions 7..=10)
    if spec.version >= 7 {
        let vinfo = bch_version_info(spec.version);
        for i in 0..18usize {
            let bit = ((vinfo >> i) & 1) != 0;
            let a = i / 3;
            let b = size - 11 + (i % 3);
            set_func(modules, is_func, size, a, b, bit);
            set_func(modules, is_func, size, b, a, bit);
        }
    }
}

fn write_format_info(modules: &mut [bool], size: usize, mask: u8) {
    let fmt = bch_format_info(mask);
    let bit = |k: usize| ((fmt >> k) & 1) != 0;

    // Copy 1 around top-left finder
    for i in 0..6 {
        modules[8 * size + i] = bit(14 - i);
    }
    modules[8 * size + 7] = bit(8);
    modules[8 * size + 8] = bit(7);
    modules[7 * size + 8] = bit(6);
    for i in 0..6 {
        modules[(5 - i) * size + 8] = bit(5 - i);
    }

    // Copy 2 along bottom-left and top-right finders
    for i in 0..7 {
        modules[(size - 1 - i) * size + 8] = bit(14 - i);
    }
    for i in 0..8 {
        modules[8 * size + (size - 8 + i)] = bit(7 - i);
    }
}

fn place_codewords(modules: &mut [bool], is_func: &[bool], size: usize, codewords: &[u8]) {
    let total_bits = codewords.len() * 8;
    let mut bit_idx = 0usize;
    let mut upward = true;
    let mut x = size - 1;

    loop {
        if x == 6 {
            x -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for col in [x, x - 1] {
                let idx = y * size + col;
                if !is_func[idx] {
                    if bit_idx < total_bits {
                        let byte = codewords[bit_idx / 8];
                        let shift = 7 - (bit_idx % 8);
                        modules[idx] = ((byte >> shift) & 1) != 0;
                        bit_idx += 1;
                    } else {
                        modules[idx] = false;
                    }
                }
            }
        }
        if x < 2 {
            break;
        }
        x -= 2;
        upward = !upward;
    }
}

fn mask_bit(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (y + x).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (y + x).is_multiple_of(3),
        4 => (y / 2 + x / 3).is_multiple_of(2),
        5 => (y * x) % 2 + (y * x) % 3 == 0,
        6 => ((y * x) % 2 + (y * x) % 3).is_multiple_of(2),
        7 => ((y + x) % 2 + (y * x) % 3).is_multiple_of(2),
        _ => false,
    }
}

fn apply_mask(modules: &mut [bool], is_func: &[bool], size: usize, mask: u8) {
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if !is_func[idx] && mask_bit(mask, x, y) {
                modules[idx] = !modules[idx];
            }
        }
    }
}

fn evaluate_penalty(modules: &[bool], size: usize) -> u32 {
    let mut penalty = 0u32;
    let get = |x: usize, y: usize| modules[y * size + x];

    // Rule 1: 5+ consecutive same-colored modules in rows and columns
    for y in 0..size {
        let mut run_color = get(0, y);
        let mut run_len = 1u32;
        for x in 1..size {
            let c = get(x, y);
            if c == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = c;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }
    for x in 0..size {
        let mut run_color = get(x, 0);
        let mut run_len = 1u32;
        for y in 1..size {
            let c = get(x, y);
            if c == run_color {
                run_len += 1;
            } else {
                if run_len >= 5 {
                    penalty += 3 + (run_len - 5);
                }
                run_color = c;
                run_len = 1;
            }
        }
        if run_len >= 5 {
            penalty += 3 + (run_len - 5);
        }
    }

    // Rule 2: 2x2 blocks of same color
    for y in 0..size - 1 {
        for x in 0..size - 1 {
            let c = get(x, y);
            if get(x + 1, y) == c && get(x, y + 1) == c && get(x + 1, y + 1) == c {
                penalty += 3;
            }
        }
    }

    // Rule 3: 1:1:3:1:1 finder-like pattern with 4 light modules on either side
    const P1: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
    const P2: [bool; 11] = [false, false, false, false, true, false, true, true, true, false, true];
    for y in 0..size {
        for x in 0..=size.saturating_sub(11) {
            let m1 = (0..11).all(|k| get(x + k, y) == P1[k]);
            let m2 = (0..11).all(|k| get(x + k, y) == P2[k]);
            if m1 || m2 {
                penalty += 40;
            }
        }
    }
    for x in 0..size {
        for y in 0..=size.saturating_sub(11) {
            let m1 = (0..11).all(|k| get(x, y + k) == P1[k]);
            let m2 = (0..11).all(|k| get(x, y + k) == P2[k]);
            if m1 || m2 {
                penalty += 40;
            }
        }
    }

    // Rule 4: Proportion of dark modules relative to 50% in 5% steps
    let dark = modules.iter().filter(|&&m| m).count();
    let total = modules.len();
    let deviation_steps = (dark * 20).abs_diff(total * 10) / total;
    penalty += (deviation_steps as u32) * 10;

    penalty
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_finder_at(qr: &QrCode, ox: usize, oy: usize) {
        for dy in 0..7 {
            for dx in 0..7 {
                let cx = dx as isize - 3;
                let cy = dy as isize - 3;
                let dist = cx.abs().max(cy.abs());
                let expected = dist == 3 || dist <= 1;
                assert_eq!(qr.get(ox + dx, oy + dy), expected, "finder mismatch at ({}, {})", ox + dx, oy + dy);
            }
        }
    }

    fn assert_timing_patterns(qr: &QrCode) {
        for i in 8..(qr.size - 8) {
            let expected = i % 2 == 0;
            assert_eq!(qr.get(i, 6), expected, "horizontal timing mismatch at x={i}");
            assert_eq!(qr.get(6, i), expected, "vertical timing mismatch at y={i}");
        }
    }

    #[test]
    fn encodes_versions_1_3_5_8_and_bounds() {
        // Version 1 (<= 14 bytes): 21x21
        let qr1 = encode(b"hello world").expect("v1");
        assert_eq!(qr1.size, 21);
        assert_eq!(qr1.modules.len(), 21 * 21);
        assert_finder_at(&qr1, 0, 0);
        assert_finder_at(&qr1, 14, 0);
        assert_finder_at(&qr1, 0, 14);
        assert_timing_patterns(&qr1);
        assert!(qr1.get(8, qr1.size - 8)); // dark module

        // Version 3 (27..=42 bytes): 29x29
        let qr3 = encode(&[b'A'; 30]).expect("v3");
        assert_eq!(qr3.size, 29);
        assert_finder_at(&qr3, 0, 0);
        assert_finder_at(&qr3, 22, 0);
        assert_finder_at(&qr3, 0, 22);
        assert_timing_patterns(&qr3);

        // Version 5 (63..=84 bytes): 37x37
        let qr5 = encode(&[b'B'; 70]).expect("v5");
        assert_eq!(qr5.size, 37);
        assert_finder_at(&qr5, 0, 0);
        assert_finder_at(&qr5, 30, 0);
        assert_finder_at(&qr5, 0, 30);
        assert_timing_patterns(&qr5);

        // ~90-byte pairing URI -> Version 6 (85..=106 bytes): 41x41, and >=123 bytes -> Version 8 (49x49)
        let uri = b"myagents://pair?url=http%3A%2F%2F100.64.0.12%3A8787&code=ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        assert!(uri.len() >= 85 && uri.len() <= 106);
        let qr_uri = encode(uri).expect("uri qr");
        assert_eq!(qr_uri.size, 41);
        assert_finder_at(&qr_uri, 0, 0);
        assert_finder_at(&qr_uri, 34, 0);
        assert_finder_at(&qr_uri, 0, 34);
        assert_timing_patterns(&qr_uri);

        // Version 8 (123..=152 bytes): 49x49, including 18-bit version info
        let v8_uri = b"myagents://pair?url=http%3A%2F%2F100.101.102.103%3A8787&code=0123456789abcdef0123456789abcdef&device=iphone-16-pro-max-primary-test";
        assert!((123..=152).contains(&v8_uri.len()));
        let qr8 = encode(v8_uri).expect("v8");
        assert_eq!(qr8.size, 49);
        assert_finder_at(&qr8, 0, 0);
        assert_finder_at(&qr8, 42, 0);
        assert_finder_at(&qr8, 0, 42);
        assert_timing_patterns(&qr8);
        assert!(qr8.get(8, qr8.size - 8));

        // Max capacity Version 10 = 213 bytes; 214 bytes returns None
        let qr10 = encode(&[b'Z'; 213]).expect("v10 max");
        assert_eq!(qr10.size, 57);
        assert!(encode(&[b'Z'; 214]).is_none());
    }

    #[test]
    fn output_is_deterministic() {
        let data = b"myagents://pair?url=http://192.168.1.42:8787&code=secret123456";
        let a = encode(data).unwrap();
        let b = encode(data).unwrap();
        assert_eq!(a.size, b.size);
        assert_eq!(a.modules, b.modules);
        assert!(!a.get(a.size, 0));
        assert!(!a.get(0, a.size));
    }

    #[test]
    fn bch_constants_match_spec() {
        assert_eq!(bch_version_info(7), 0x07C94);
        assert_eq!(bch_format_info(0), 0x5412);
        assert_eq!(bch_format_info(1), 0x5125);
    }
}
