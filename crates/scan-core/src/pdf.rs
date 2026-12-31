//! Writes pages as a PDF that can be searched.

use std::collections::BTreeMap;

use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::types::{CidFontType, FontFlags, SystemInfo, TextRenderingMode};
use pdf_writer::{Content, Date, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use rayon::prelude::*;

use crate::export::{self, EncodeError};
use crate::look::Picture;
use crate::ocr::Word;
use crate::{APP_NAME, glyphless, sizing};

pub struct PdfPage<'a> {
    pub picture: &'a Picture,
    /// Pixels per inch, which gives the page its real size.
    pub dpi: u32,
    /// Recognized words, in pixels of `picture`.
    pub words: &'a [Word],
}

#[derive(Debug, Clone, Default)]
pub struct Meta {
    pub title: String,
    /// Year, month, day, hour, minute.
    pub created: Option<(u16, u8, u8, u8, u8)>,
}

const FONT: Name = Name(b"F");
const IMAGE: Name = Name(b"Im");
const FONT_NAME: Name = Name(b"Glyphless");

/// The map from character codes back to text: every code is its own UTF-16 unit.
fn unicode_map() -> Vec<u8> {
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    // A range may only run over the low byte; surrogate codes stand for nothing.
    let highs: Vec<u32> = (0..256).filter(|h| !(0xd8..0xe0).contains(h)).collect();
    for block in highs.chunks(100) {
        map.push_str(&format!("{} beginbfrange\n", block.len()));
        for h in block {
            map.push_str(&format!("<{h:02X}00> <{h:02X}FF> <{h:02X}00>\n"));
        }
        map.push_str("endbfrange\n");
    }
    map.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    map.into_bytes()
}

fn codes(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| u16::try_from(c as u32).unwrap_or(0xfffd))
        .flat_map(u16::to_be_bytes)
        .collect()
}

/// Draws the words unseen over the picture, each stretched to its box. Words of
/// one line share a baseline and a size, so that they are read as one line.
fn text_layer(content: &mut Content, words: &[Word], point: f32, height: f32) {
    let mut lines: BTreeMap<(u32, u32, u32), (u32, u32)> = BTreeMap::new();
    for w in words {
        let line = lines.entry(w.line).or_insert((w.top, w.top + w.height));
        line.0 = line.0.min(w.top);
        line.1 = line.1.max(w.top + w.height);
    }
    content.begin_text();
    content.set_text_rendering_mode(TextRenderingMode::Invisible);
    for (i, word) in words.iter().enumerate() {
        let (top, bottom) = lines[&word.line];
        let size = (bottom - top) as f32 * point;
        let count = word.text.chars().count();
        if count == 0 || size <= 0.0 {
            continue;
        }
        let natural = count as f32 * glyphless::ADVANCE / 1000.0 * size;
        content.set_font(FONT, size);
        content.set_horizontal_scaling(word.width as f32 * point / natural * 100.0);
        // The font reaches a fifth of its size below the baseline.
        let baseline = height - bottom as f32 * point + size * 0.2;
        content.set_text_matrix([1.0, 0.0, 0.0, 1.0, word.left as f32 * point, baseline]);
        let mut text = word.text.clone();
        if words.get(i + 1).is_some_and(|next| next.line == word.line) {
            text.push(' ');
        }
        content.show(Str(&codes(&text)));
    }
    content.end_text();
}

/// The page's picture as compressed data.
enum Data {
    Jpeg(Vec<u8>, bool),
    Fax(Vec<u8>),
}

/// CCITT Group 4, the fax code made for black and white pages.
fn group4(page: &image::GrayImage) -> Vec<u8> {
    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in page.as_raw().chunks_exact(page.width() as usize) {
        let pels = row.iter().map(|&v| {
            if v < 128 {
                fax::Color::Black
            } else {
                fax::Color::White
            }
        });
        // Writing into memory cannot fail.
        let Ok(()) = encoder.encode_line(pels, page.width());
    }
    let Ok(writer) = encoder.finish();
    writer.finish()
}

fn compress(page: &PdfPage, quality: u8) -> Result<Data, EncodeError> {
    Ok(match page.picture {
        Picture::BlackWhite(g) => Data::Fax(group4(g)),
        Picture::Color(_) => Data::Jpeg(export::jpeg(page.picture, page.dpi, quality)?, true),
        Picture::Gray(_) => Data::Jpeg(export::jpeg(page.picture, page.dpi, quality)?, false),
    })
}

/// A PDF written one page at a time, so that only the compressed pages are held.
pub struct Writer {
    pdf: Pdf,
    next: i32,
    pages: Vec<Ref>,
    quality: u8,
    words: bool,
}

// The objects every document has come first, under these numbers.
const CATALOG: Ref = Ref::new(1);
const TREE: Ref = Ref::new(2);
const INFO: Ref = Ref::new(3);
const TYPE0: Ref = Ref::new(4);
const CID: Ref = Ref::new(5);
const DESCRIPTOR: Ref = Ref::new(6);
const FONT_FILE: Ref = Ref::new(7);
const UNICODE: Ref = Ref::new(8);
const GLYPHS: Ref = Ref::new(9);
const FIRST_PAGE: i32 = 10;

impl Writer {
    pub fn new(meta: &Meta, quality: u8) -> Writer {
        let mut pdf = Pdf::new();
        let mut document = pdf.document_info(INFO);
        document.producer(TextStr(APP_NAME));
        if !meta.title.is_empty() {
            document.title(TextStr(&meta.title));
        }
        if let Some((year, month, day, hour, minute)) = meta.created {
            document.creation_date(
                Date::new(year)
                    .month(month)
                    .day(day)
                    .hour(hour)
                    .minute(minute),
            );
        }
        document.finish();
        Writer {
            pdf,
            next: FIRST_PAGE,
            pages: Vec::new(),
            quality,
            words: false,
        }
    }

    pub fn add(&mut self, page: &PdfPage) -> Result<(), EncodeError> {
        let data = compress(page, self.quality)?;
        self.push(page, data);
        Ok(())
    }

    fn push(&mut self, page: &PdfPage, data: Data) {
        let [page_id, image_id, content_id] = [0, 1, 2].map(|i| Ref::new(self.next + i));
        self.next += 3;
        self.pages.push(page_id);
        self.words |= !page.words.is_empty();
        let pdf = &mut self.pdf;
        let (w, h) = match page.picture {
            Picture::Color(c) => c.dimensions(),
            Picture::Gray(g) | Picture::BlackWhite(g) => g.dimensions(),
        };
        let point = 72.0 / page.dpi.max(1) as f32;
        // A page of a common size has exactly that size, not the one of its rounded pixels.
        let (pw, ph) =
            sizing::points(w, h, page.dpi).unwrap_or((w as f32 * point, h as f32 * point));
        let bytes = match &data {
            Data::Jpeg(b, _) | Data::Fax(b) => b,
        };
        let mut object = pdf.image_xobject(image_id, bytes);
        object.width(w as i32).height(h as i32);
        match data {
            Data::Jpeg(_, colored) => {
                object.filter(Filter::DctDecode);
                object.bits_per_component(8);
                if colored {
                    object.color_space().device_rgb();
                } else {
                    object.color_space().device_gray();
                }
            }
            Data::Fax(_) => {
                object.filter(Filter::CcittFaxDecode);
                object.bits_per_component(1);
                object.color_space().device_gray();
                object.decode_parms().k(-1).columns(w as i32).rows(h as i32);
            }
        }
        object.finish();

        let mut content = Content::new();
        content.save_state();
        content.transform([pw, 0.0, 0.0, ph, 0.0, 0.0]);
        content.x_object(IMAGE);
        content.restore_state();
        if !page.words.is_empty() {
            text_layer(&mut content, page.words, point, ph);
        }
        pdf.stream(content_id, &compress_to_vec_zlib(&content.finish(), 6))
            .filter(Filter::FlateDecode);

        let mut object = pdf.page(page_id);
        object
            .parent(TREE)
            .media_box(Rect::new(0.0, 0.0, pw, ph))
            .contents(content_id);
        let mut resources = object.resources();
        resources.x_objects().pair(IMAGE, image_id);
        if !page.words.is_empty() {
            resources.fonts().pair(FONT, TYPE0);
        }
    }

    /// The finished document. A document without pages is refused.
    pub fn finish(mut self) -> Result<Vec<u8>, EncodeError> {
        if self.pages.is_empty() {
            return Err(EncodeError("no pages".into()));
        }
        let pdf = &mut self.pdf;
        pdf.catalog(CATALOG).pages(TREE);
        pdf.pages(TREE)
            .kids(self.pages.iter().copied())
            .count(self.pages.len() as i32);
        if self.words {
            text_font(pdf);
        }
        Ok(self.pdf.finish())
    }
}

/// The font the unseen words are set in.
fn text_font(pdf: &mut Pdf) {
    let system = SystemInfo {
        registry: Str(b"Adobe"),
        ordering: Str(b"Identity"),
        supplement: 0,
    };
    pdf.type0_font(TYPE0)
        .base_font(FONT_NAME)
        .encoding_predefined(Name(b"Identity-H"))
        .descendant_font(CID)
        .to_unicode(UNICODE);
    pdf.cid_font(CID)
        .subtype(CidFontType::Type2)
        .base_font(FONT_NAME)
        .system_info(system)
        .font_descriptor(DESCRIPTOR)
        .default_width(glyphless::ADVANCE)
        .cid_to_gid_map_stream(GLYPHS);
    pdf.font_descriptor(DESCRIPTOR)
        .name(FONT_NAME)
        .flags(FontFlags::FIXED_PITCH | FontFlags::NON_SYMBOLIC)
        .bbox(Rect::new(0.0, -200.0, glyphless::ADVANCE, 800.0))
        .italic_angle(0.0)
        .ascent(800.0)
        .descent(-200.0)
        .cap_height(800.0)
        .stem_v(80.0)
        .font_file2(FONT_FILE);
    let program = glyphless::font();
    pdf.stream(FONT_FILE, &program)
        .pair(Name(b"Length1"), program.len() as i32);
    let unicode = unicode_map();
    pdf.stream(UNICODE, &compress_to_vec_zlib(&unicode, 6))
        .filter(Filter::FlateDecode);
    // Every character code shows the one empty glyph.
    let all = [0u8, 1].repeat(65536);
    pdf.stream(GLYPHS, &compress_to_vec_zlib(&all, 6))
        .filter(Filter::FlateDecode);
}

pub fn write(pages: &[PdfPage], meta: &Meta, quality: u8) -> Result<Vec<u8>, EncodeError> {
    // Compressing is the slow part and each page is on its own.
    let data = pages
        .par_iter()
        .map(|p| compress(p, quality))
        .collect::<Result<Vec<_>, _>>()?;
    let mut writer = Writer::new(meta, quality);
    for (page, data) in pages.iter().zip(data) {
        writer.push(page, data);
    }
    writer.finish()
}
