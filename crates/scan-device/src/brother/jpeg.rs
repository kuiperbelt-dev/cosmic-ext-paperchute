//! Reads a baseline JPEG as it arrives, a row of blocks at a time, so that a page shows while
//! it comes and one whose data stops early gives exactly the rows that came. The scanner states
//! the height it was asked for and stops where the paper ends.

/// The longest header before the picture data.
const MOST_HEADER: usize = 128 * 1024;
const MOST_WIDTH: usize = 16_384;
const MOST_HEIGHT: usize = 40_000;
/// More than any row of blocks takes: data that waits beyond it will never be read.
const MOST_UNREAD: usize = 2 * 1024 * 1024;

/// Where each coefficient goes, in the order they are written.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bad(pub &'static str);

#[derive(Clone)]
struct Huffman {
    /// The greatest code of each length, -1 where there is none.
    most: [i32; 17],
    /// What to add to a code of each length to find its value.
    offset: [i32; 17],
    values: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Component {
    id: u8,
    across: usize,
    down: usize,
    quant: usize,
    dc: usize,
    ac: usize,
}

#[derive(Default)]
struct Tables {
    quant: [Option<[u16; 64]>; 4],
    dc: [Option<Huffman>; 4],
    ac: [Option<Huffman>; 4],
    restart: usize,
}

struct Picture {
    width: usize,
    height: usize,
    parts: Vec<Component>,
    /// The size of a unit of blocks in pixels, and how many make a row.
    unit: (usize, usize),
    units: usize,
}

/// Where the reading of the picture data stands.
#[derive(Clone, Copy, Default)]
struct Bits {
    at: usize,
    held: u32,
    count: u32,
}

enum Stop {
    /// The data ends here, for now or for good.
    Short,
    Bad(Bad),
}

impl Bits {
    fn bit(&mut self, data: &[u8]) -> Result<u32, Stop> {
        if self.count == 0 {
            let byte = *data.get(self.at).ok_or(Stop::Short)?;
            if byte == 0xff {
                // A zero after it makes it data; anything else is a marker.
                match data.get(self.at + 1) {
                    Some(0) => self.at += 2,
                    _ => return Err(Stop::Short),
                }
            } else {
                self.at += 1;
            }
            self.held = u32::from(byte);
            self.count = 8;
        }
        self.count -= 1;
        Ok((self.held >> self.count) & 1)
    }

    fn value(&mut self, data: &[u8], table: &Huffman) -> Result<u8, Stop> {
        let mut code = 0;
        for length in 1..=16 {
            code = (code << 1) | self.bit(data)? as i32;
            if code <= table.most[length] {
                let at = usize::try_from(code + table.offset[length]).ok();
                return at
                    .and_then(|i| table.values.get(i).copied())
                    .ok_or(Stop::Bad(Bad("code")));
            }
        }
        Err(Stop::Bad(Bad("code")))
    }

    /// A number of `size` bits, negative when its first bit is zero.
    fn number(&mut self, data: &[u8], size: u32) -> Result<i32, Stop> {
        let mut value = 0;
        for _ in 0..size {
            value = (value << 1) | self.bit(data)? as i32;
        }
        if size > 0 && value < 1 << (size - 1) {
            value -= (1 << size) - 1;
        }
        Ok(value)
    }
}

#[derive(Default)]
pub struct Jpeg {
    data: Vec<u8>,
    tables: Tables,
    picture: Option<Picture>,
    /// The header is read up to here; once the picture data starts, `bits` takes over.
    read: usize,
    started: bool,
    bits: Bits,
    last: [i32; 3],
    /// Units decoded in the row under way, and in all.
    unit: usize,
    units: usize,
    restarts: u8,
    /// The row under way, one plane a component.
    planes: Vec<Vec<u8>>,
    /// Picture rows handed out.
    rows: usize,
}

fn be16(bytes: &[u8], at: usize) -> usize {
    usize::from(bytes[at]) << 8 | usize::from(bytes[at + 1])
}

impl Tables {
    fn quant(&mut self, mut part: &[u8]) -> Result<(), Bad> {
        while let Some((&head, rest)) = part.split_first() {
            let (wide, id) = (head >> 4, usize::from(head & 15));
            let bytes = if wide == 0 { 64 } else { 128 };
            if wide > 1 || id > 3 || rest.len() < bytes {
                return Err(Bad("quantization table"));
            }
            let mut table = [0; 64];
            for (i, value) in table.iter_mut().enumerate() {
                *value = if wide == 0 {
                    u16::from(rest[i])
                } else {
                    be16(rest, 2 * i) as u16
                };
            }
            self.quant[id] = Some(table);
            part = &rest[bytes..];
        }
        Ok(())
    }

    fn huffman(&mut self, mut part: &[u8]) -> Result<(), Bad> {
        while !part.is_empty() {
            let bad = Bad("Huffman table");
            if part.len() < 17 {
                return Err(bad);
            }
            let (kind, id) = (part[0] >> 4, usize::from(part[0] & 15));
            let counts = &part[1..17];
            let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
            if kind > 1 || id > 3 || total > 256 || part.len() < 17 + total {
                return Err(bad);
            }
            let mut table = Huffman {
                most: [-1; 17],
                offset: [0; 17],
                values: part[17..17 + total].to_vec(),
            };
            let (mut code, mut index) = (0, 0);
            for length in 1..=16 {
                let count = i32::from(counts[length - 1]);
                if count > 0 {
                    table.offset[length] = index - code;
                    code += count;
                    index += count;
                    table.most[length] = code - 1;
                }
                if code > 1 << length {
                    return Err(bad);
                }
                code <<= 1;
            }
            let into = if kind == 0 {
                &mut self.dc
            } else {
                &mut self.ac
            };
            into[id] = Some(table);
            part = &part[17 + total..];
        }
        Ok(())
    }
}

fn frame(part: &[u8]) -> Result<Picture, Bad> {
    let bad = Bad("frame header");
    if part.len() < 6 || part[0] != 8 {
        return Err(bad);
    }
    let (height, width) = (be16(part, 1), be16(part, 3));
    let count = usize::from(part[5]);
    if width == 0 || width > MOST_WIDTH || height == 0 || height > MOST_HEIGHT {
        return Err(Bad("picture size"));
    }
    if (count != 1 && count != 3) || part.len() < 6 + 3 * count {
        return Err(bad);
    }
    let mut parts = Vec::new();
    for c in part[6..6 + 3 * count].chunks_exact(3) {
        let (mut across, mut down) = (usize::from(c[1] >> 4), usize::from(c[1] & 15));
        if !(1..=2).contains(&across) || !(1..=2).contains(&down) || c[2] > 3 {
            return Err(bad);
        }
        // A picture of one component is written block by block, whatever it says.
        if count == 1 {
            (across, down) = (1, 1);
        }
        parts.push(Component {
            id: c[0],
            across,
            down,
            quant: usize::from(c[2]),
            dc: 0,
            ac: 0,
        });
    }
    let across = parts.iter().map(|c| c.across).max().unwrap_or(1);
    let down = parts.iter().map(|c| c.down).max().unwrap_or(1);
    let unit = (8 * across, 8 * down);
    Ok(Picture {
        width,
        height,
        parts,
        unit,
        units: width.div_ceil(unit.0),
    })
}

fn scan_header(part: &[u8], picture: &mut Picture) -> Result<(), Bad> {
    let bad = Bad("scan header");
    let count = usize::from(*part.first().ok_or(bad)?);
    if count != picture.parts.len() || part.len() < 1 + 2 * count {
        return Err(bad);
    }
    for (c, of) in picture.parts.iter_mut().zip(part[1..].chunks_exact(2)) {
        if of[0] != c.id || of[1] >> 4 > 3 || of[1] & 15 > 3 {
            return Err(bad);
        }
        (c.dc, c.ac) = (usize::from(of[1] >> 4), usize::from(of[1] & 15));
    }
    Ok(())
}

/// The pixels of one block, from its coefficients.
fn inverse(block: &[f32; 64], flat: bool, to: &mut [u8], row: usize) {
    let level = |v: f32| (v + 128.5).clamp(0.0, 255.0) as u8;
    if flat {
        let value = level(block[0] / 8.0);
        (0..8).for_each(|y| to[y * row..y * row + 8].fill(value));
        return;
    }
    static COSINES: std::sync::OnceLock<[f32; 64]> = std::sync::OnceLock::new();
    let cosines = COSINES.get_or_init(|| {
        std::array::from_fn(|i| {
            let (x, u) = (i / 8, i % 8);
            let scale = if u == 0 {
                std::f32::consts::FRAC_1_SQRT_2
            } else {
                1.0
            };
            let angle = ((2 * x + 1) * u) as f32 * std::f32::consts::PI / 16.0;
            0.5 * scale * angle.cos()
        })
    });
    let mut half = [0.0; 64];
    for (out, line) in half.chunks_exact_mut(8).zip(block.chunks_exact(8)) {
        for (x, value) in out.iter_mut().enumerate() {
            let c = &cosines[8 * x..8 * x + 8];
            *value = line.iter().zip(c).map(|(a, b)| a * b).sum();
        }
    }
    for x in 0..8 {
        for y in 0..8 {
            let c = &cosines[8 * y..8 * y + 8];
            let sum: f32 = c.iter().enumerate().map(|(v, c)| half[8 * v + x] * c).sum();
            to[y * row + x] = level(sum);
        }
    }
}

impl Jpeg {
    pub fn push(&mut self, data: &[u8]) {
        // What has been read is dropped, so that only the data not yet decoded is held.
        if self.started && self.bits.at > 64 * 1024 {
            self.data.drain(..self.bits.at);
            self.bits.at = 0;
        }
        self.data.extend_from_slice(data);
    }

    /// The width and the height the header states, once it is read.
    pub fn size(&self) -> Option<(usize, usize)> {
        let picture = self.picture.as_ref().filter(|_| self.started)?;
        Some((picture.width, picture.height))
    }

    fn header(&mut self) -> Result<(), Bad> {
        while !self.started {
            if self.read > MOST_HEADER {
                return Err(Bad("header too long"));
            }
            let left = &self.data[self.read..];
            if self.read == 0 {
                if left.len() < 2 {
                    return Ok(());
                }
                if left[..2] != [0xff, 0xd8] {
                    return Err(Bad("not a JPEG"));
                }
                self.read = 2;
                continue;
            }
            if left.len() < 2 {
                return Ok(());
            }
            if left[0] != 0xff {
                return Err(Bad("marker"));
            }
            let marker = left[1];
            if marker == 0xff {
                self.read += 1;
                continue;
            }
            if left.len() < 4 {
                return Ok(());
            }
            let length = be16(left, 2);
            if length < 2 {
                return Err(Bad("marker length"));
            }
            let Some(part) = left.get(4..2 + length) else {
                return Ok(());
            };
            match marker {
                0xc0 | 0xc1 => self.picture = Some(frame(part)?),
                0xc4 => self.tables.huffman(part)?,
                0xc2..=0xcf => return Err(Bad("not a baseline JPEG")),
                0xdb => self.tables.quant(part)?,
                0xdd if part.len() >= 2 => self.tables.restart = be16(part, 0),
                0xda => {
                    let picture = self.picture.as_mut().ok_or(Bad("no frame header"))?;
                    scan_header(part, picture)?;
                    let units = picture.units;
                    self.planes = picture
                        .parts
                        .iter()
                        .map(|c| vec![0; units * c.across * 8 * c.down * 8])
                        .collect();
                    self.started = true;
                    self.bits.at = self.read + 2 + length;
                }
                _ => {}
            }
            self.read += 2 + length;
        }
        Ok(())
    }

    /// Decodes one unit of blocks into the row under way.
    fn decode_unit(&mut self) -> Result<(), Stop> {
        let Some(picture) = &self.picture else {
            return Err(Stop::Short);
        };
        let mut bits = self.bits;
        let mut last = self.last;
        let mut restarts = self.restarts;
        let interval = self.tables.restart;
        if interval > 0 && self.units > 0 && self.units.is_multiple_of(interval) {
            // The bits left of the byte are padding.
            let mut at = bits.at;
            // Any number of fill bytes may stand before a marker.
            while self.data.get(at..at + 2) == Some(&[0xff, 0xff]) {
                at += 1;
            }
            let Some(marker) = self.data.get(at..at + 2) else {
                return Err(Stop::Short);
            };
            // The picture may end here, as one whose page stopped early does.
            if marker == [0xff, 0xd9] {
                return Err(Stop::Short);
            }
            if marker != [0xff, 0xd0 + restarts % 8] {
                return Err(Stop::Bad(Bad("restart marker")));
            }
            bits = Bits {
                at: at + 2,
                ..Bits::default()
            };
            restarts = (restarts + 1) % 8;
            last = [0; 3];
        }
        for (i, c) in picture.parts.iter().enumerate() {
            let missing = Stop::Bad(Bad("a table is missing"));
            let (Some(dc), Some(ac), Some(quant)) = (
                &self.tables.dc[c.dc],
                &self.tables.ac[c.ac],
                &self.tables.quant[c.quant],
            ) else {
                return Err(missing);
            };
            let row = picture.units * c.across * 8;
            for down in 0..c.down {
                for across in 0..c.across {
                    let mut block = [0.0f32; 64];
                    let size = bits.value(&self.data, dc)?;
                    if size > 15 {
                        return Err(Stop::Bad(Bad("coefficient size")));
                    }
                    let step = bits.number(&self.data, u32::from(size))?;
                    last[i] = last[i].saturating_add(step).clamp(-32768, 32767);
                    block[0] = last[i] as f32 * f32::from(quant[0]);
                    let mut flat = true;
                    let mut k = 1;
                    while k < 64 {
                        let code = bits.value(&self.data, ac)?;
                        let (run, size) = (usize::from(code >> 4), u32::from(code & 15));
                        if size == 0 {
                            if run != 15 {
                                break;
                            }
                            k += 16;
                            continue;
                        }
                        k += run;
                        if k > 63 {
                            return Err(Stop::Bad(Bad("too many coefficients")));
                        }
                        let value = bits.number(&self.data, size)?;
                        block[ZIGZAG[k]] = value as f32 * f32::from(quant[k]);
                        flat = false;
                        k += 1;
                    }
                    let at = down * 8 * row + (self.unit * c.across + across) * 8;
                    inverse(&block, flat, &mut self.planes[i][at..], row);
                }
            }
        }
        self.bits = bits;
        self.last = last;
        self.restarts = restarts;
        self.unit += 1;
        self.units += 1;
        Ok(())
    }

    /// Appends the next row of blocks to `out`, the first `width` pixels of each line, as gray
    /// or as RGB, and returns how many lines that is: none while more data is needed.
    pub fn rows(&mut self, width: usize, gray: bool, out: &mut Vec<u8>) -> Result<usize, Bad> {
        self.header()?;
        let Some(picture) = self.picture.as_ref().filter(|_| self.started) else {
            return Ok(0);
        };
        if self.rows >= picture.height {
            // Whatever follows the picture is not held.
            self.data.clear();
            self.bits = Bits::default();
            return Ok(0);
        }
        let units = picture.units;
        while self.unit < units {
            match self.decode_unit() {
                Ok(()) => {}
                Err(Stop::Short) if self.data.len() - self.bits.at > MOST_UNREAD => {
                    return Err(Bad("data after the end"));
                }
                Err(Stop::Short) => return Ok(0),
                Err(Stop::Bad(bad)) => return Err(bad),
            }
        }
        self.unit = 0;
        let Some(picture) = &self.picture else {
            return Ok(0);
        };
        let lines = picture.unit.1.min(picture.height - self.rows);
        let width = width.min(picture.width);
        for y in 0..lines {
            // The line of each plane and how many pixels share one of its samples.
            let sample = |i: usize| {
                let c = &picture.parts[i];
                let (share_x, share_y) = (
                    picture.unit.0 / (8 * c.across),
                    picture.unit.1 / (8 * c.down),
                );
                let row = units * c.across * 8;
                (&self.planes[i][y / share_y * row..][..row], share_x)
            };
            let (light, light_share) = sample(0);
            if picture.parts.len() == 1 {
                for x in 0..width {
                    let v = light[x / light_share];
                    out.extend(std::iter::repeat_n(v, if gray { 1 } else { 3 }));
                }
                continue;
            }
            if gray {
                out.extend((0..width).map(|x| light[x / light_share]));
                continue;
            }
            let (blue, blue_share) = sample(1);
            let (red, red_share) = sample(2);
            for x in 0..width {
                let l = (i32::from(light[x / light_share]) << 16) + (1 << 15);
                let b = i32::from(blue[x / blue_share]) - 128;
                let r = i32::from(red[x / red_share]) - 128;
                let pixel = [l + 91_881 * r, l - 22_554 * b - 46_802 * r, l + 116_130 * b];
                out.extend(pixel.map(|v| (v >> 16).clamp(0, 255) as u8));
            }
        }
        self.rows += lines;
        Ok(lines)
    }
}

#[cfg(test)]
mod tests;
