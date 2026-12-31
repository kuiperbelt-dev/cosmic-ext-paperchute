//! A font whose one glyph draws nothing, for text that is searched and never
//! seen. Every character is half as wide as the type is high.

/// Width of every character, in thousandths of the type size.
pub const ADVANCE: f32 = 500.0;

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// The TrueType file: the missing glyph and one empty glyph.
pub fn font() -> Vec<u8> {
    let em = 1000u16;
    let mut head = words(&[1, 0, 1, 0, 0, 0, 0x5f0f, 0x3cf5, 0, em]);
    head.extend([0; 16]);
    // Bounding box, style, smallest size, direction, short offsets, format.
    head.extend(words(&[0, 0, 500, 1000, 0, 8, 2, 0, 0]));
    let hhea = words(&[
        1,
        0,
        800,
        -200i16 as u16,
        0,
        500,
        0,
        0,
        500,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        2,
    ]);
    let mut maxp = words(&[1, 0, 2]);
    maxp.extend([0; 26]);
    let tables: [(&[u8; 4], Vec<u8>); 6] = [
        (b"glyf", Vec::new()),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(&[500, 0, 500, 0])),
        (b"loca", words(&[0, 0, 0])),
        (b"maxp", maxp),
    ];
    let mut out = words(&[1, 0, tables.len() as u16, 64, 2, 32]);
    let mut at = out.len() + tables.len() * 16;
    let mut body = Vec::new();
    for (tag, data) in &tables {
        let mut padded = data.clone();
        padded.resize(data.len().div_ceil(4) * 4, 0);
        let sum = padded.chunks_exact(4).fold(0u32, |s, c| {
            s.wrapping_add(u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
        });
        out.extend_from_slice(*tag);
        for v in [sum, at as u32, data.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        at += padded.len();
        body.extend(padded);
    }
    out.extend(body);
    out
}
