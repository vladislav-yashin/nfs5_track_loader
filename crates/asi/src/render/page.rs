//! Texture page bookkeeping and classification.
//!
//! The engine allocates its texture pages through the renderer plug-in:
//! `talloc@20` allocates, `tupdate@12` uploads pixels and `tfree@4` releases.
//! The accelerated path draws those pages through a texture of its own, so it
//! cannot reuse the plug-in's texture object: it keeps a record of which handle
//! exists with which size, and the pixels it needs to build that texture from.
//!
//! Pages arrive in format `0x06`, four bytes a pixel in `0xAARRGGBB` order, so
//! the alpha channel is the fourth byte of every pixel. The alpha channel alone
//! decides how a page has to be drawn: a page whose alphas are all `0x00` or
//! `0xFF` is a cut-out, which the depth test lets the accelerated path draw in
//! any order, while a page carrying any fractional alpha has to be blended in
//! the order the engine submitted it. [`Histogram`] is that decision, taken once
//! per page on its first upload, and [`PageTable::report`] is how it reaches the
//! session log.
//!
//! The table stores nothing it cannot draw: an allocation of no area and an
//! upload whose length is not the page's own byte count are both refused, since
//! a texture built from either would be the wrong size for every later draw.
// The table and its report are the contract this module documents: the
// interception fills the table and the session log prints the report, and both
// stay here so the classification is checked by tests without a game process.
#![cfg_attr(not(test), allow(dead_code))]

/// The page format the engine allocates: argb8888, four bytes a pixel.
pub const FORMAT_ARGB8888: u32 = 0x06;

/// Bytes one argb8888 pixel occupies.
const BYTES_PER_PIXEL: usize = 4;

/// Offset of the alpha byte within an argb8888 pixel.
const ALPHA_OFFSET: usize = 3;

/// What the engine asked for when it allocated a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageMeta {
    /// Width in pixels, as `talloc` was called.
    pub width: u32,
    /// Height in pixels, as `talloc` was called.
    pub height: u32,
    /// The format the plug-in was asked for, normally [`FORMAT_ARGB8888`].
    pub format: u32,
}

impl PageMeta {
    /// Number of pixels the page covers.
    ///
    /// The product saturates, so a size the engine could not have meant reports
    /// the largest representable count instead of overflowing; such a page is
    /// degenerate and refused by [`PageTable::allocate`] anyway.
    #[must_use]
    pub fn pixels(&self) -> usize {
        (self.width as usize).saturating_mul(self.height as usize)
    }

    /// Bytes in the top mip as supplied through the driver ABI.
    pub fn upload_bytes(&self) -> Option<usize> {
        let bpp = match self.format & 0xff {
            3 | 4 | 7 => 2,
            FORMAT_ARGB8888 => 4,
            _ => return None,
        };
        self.pixels().checked_mul(bpp)
    }

    /// Number of bytes one decoded image of this page carries, at four bytes a pixel.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.pixels().saturating_mul(BYTES_PER_PIXEL)
    }
}

/// One page the engine allocated, and the last pixels uploaded to it.
#[derive(Debug)]
pub struct Page {
    meta: PageMeta,
    pixels: Vec<u8>,
    uploads: u32,
    classification: Option<Class>,
}

impl Page {
    /// The size and format the page was allocated with.
    #[must_use]
    pub fn meta(&self) -> PageMeta {
        self.meta
    }

    /// The pixels of the last accepted upload, argb8888, or an empty slice while
    /// the page has none.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// How many uploads were accepted for this page.
    #[must_use]
    pub fn uploads(&self) -> u32 {
        self.uploads
    }

    /// How the page has to be drawn, settled by its first upload, or `None`
    /// while no pixels have arrived.
    #[must_use]
    pub fn classification(&self) -> Option<Class> {
        self.classification
    }
}

/// How a page has to be drawn, from its alpha channel alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Every alpha is `0x00` or `0xFF`: the page is drawn with a cut-out test
    /// under the depth test and needs no submission order.
    Cutout,
    /// At least one alpha is fractional: the page is drawn blended, in the
    /// order the engine submitted it.
    Blended,
}

impl Class {
    /// Stable wording for the log.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Cutout => "cutout",
            Self::Blended => "blended",
        }
    }
}

/// Alpha histogram of one page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Histogram {
    /// Pixels whose alpha is `0x00`.
    pub transparent: u32,
    /// Pixels whose alpha is `0xFF`.
    pub opaque: u32,
    /// Pixels whose alpha is any other value.
    pub partial: u32,
}

impl Histogram {
    /// Tallies the alpha bytes of an argb8888 image (every fourth byte, starting
    /// at 3).
    ///
    /// A trailing group shorter than a pixel is not tallied: only whole pixels
    /// are counted.
    #[must_use]
    pub fn of_argb8888(pixels: &[u8]) -> Self {
        pixels
            .as_chunks::<BYTES_PER_PIXEL>()
            .0
            .iter()
            .map(|pixel| pixel[ALPHA_OFFSET])
            .fold(Self::default(), |mut tally, alpha| {
                match alpha {
                    0x00 => tally.transparent = tally.transparent.saturating_add(1),
                    0xFF => tally.opaque = tally.opaque.saturating_add(1),
                    _ => tally.partial = tally.partial.saturating_add(1),
                }
                tally
            })
    }

    /// Total pixels tallied.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.transparent
            .saturating_add(self.opaque)
            .saturating_add(self.partial)
    }

    /// The class the tally implies: every alpha in {0, 255} is [`Class::Cutout`],
    /// any fractional alpha is [`Class::Blended`].
    #[must_use]
    pub fn classify(&self) -> Class {
        if self.partial == 0 {
            Class::Cutout
        } else {
            Class::Blended
        }
    }

    /// Whether the tally covers no pixel at all.
    ///
    /// A zero histogram classifies as [`Class::Cutout`] but has nothing to draw;
    /// this reports that case so the log can say so rather than claim a page is a
    /// cut-out because it is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }
}

/// The pages the engine has allocated this session.
///
/// Pages are keyed by the handle the plug-in returned and kept in allocation
/// order, so the report reads in the order the engine asked for them.
#[derive(Debug, Default)]
pub struct PageTable {
    pages: Vec<(u32, Page)>,
}

impl PageTable {
    /// An empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an allocation and returns the meta that was stored, which is
    /// `None` when the size is degenerate (zero width or height) or the page is
    /// already known.
    pub fn allocate(
        &mut self,
        handle: u32,
        width: u32,
        height: u32,
        format: u32,
    ) -> Option<PageMeta> {
        let meta = PageMeta {
            width,
            height,
            format,
        };
        if meta.pixels() == 0 || self.get(handle).is_some() {
            return None;
        }
        self.pages.push((
            handle,
            Page {
                meta,
                pixels: Vec::new(),
                uploads: 0,
                classification: None,
            },
        ));
        Some(meta)
    }

    /// Records an upload; the slice must be exactly [`PageMeta::bytes`] long,
    /// otherwise nothing is stored and `false` is returned.
    ///
    /// The pixels replace the page's previous ones, and the first upload of a
    /// page also settles its [`Class`]: the classification describes what the
    /// accelerated path has to draw, so it must not change under later uploads.
    pub fn upload(&mut self, handle: u32, pixels: &[u8]) -> bool {
        let Some(page) = self.page_mut(handle) else {
            return false;
        };
        if Some(pixels.len()) != page.meta.upload_bytes() {
            return false;
        }
        page.pixels.clear();
        match page.meta.format & 0xff {
            FORMAT_ARGB8888 => page.pixels.extend_from_slice(pixels),
            format => {
                for pixel in pixels.as_chunks::<2>().0 {
                    let v = u16::from_le_bytes(*pixel);
                    let channel =
                        |shift: u32, mask: u16| (((v >> shift) & mask) * 255 / mask) as u8;
                    let bgra = match format {
                        3 => [
                            channel(0, 31),
                            channel(5, 31),
                            channel(10, 31),
                            channel(15, 1),
                        ],
                        4 => [channel(0, 31), channel(5, 63), channel(11, 31), 255],
                        7 => [
                            channel(0, 15),
                            channel(4, 15),
                            channel(8, 15),
                            channel(12, 15),
                        ],
                        _ => return false,
                    };
                    page.pixels.extend_from_slice(&bgra);
                }
            }
        }
        page.uploads = page.uploads.saturating_add(1);
        if page.classification.is_none() {
            page.classification = Some(Histogram::of_argb8888(&page.pixels).classify());
        }
        true
    }

    /// Forgets a page when the engine frees it. Returns whether it existed.
    pub fn free(&mut self, handle: u32) -> bool {
        let Some(position) = self
            .pages
            .iter()
            .position(|(existing, _)| *existing == handle)
        else {
            return false;
        };
        self.pages.remove(position);
        true
    }

    /// The page with that handle, if the engine allocated one.
    #[must_use]
    pub fn get(&self, handle: u32) -> Option<&Page> {
        self.pages
            .iter()
            .find(|(existing, _)| *existing == handle)
            .map(|(_, page)| page)
    }

    /// How many pages the table holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    /// Whether the table holds no page.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Drops every page, used when the device is re-captured.
    pub fn clear(&mut self) {
        self.pages.clear();
    }

    /// One line naming the pages and their classification, for the session log.
    ///
    /// A page that has not been uploaded yet is reported as unclassified rather
    /// than as a cut-out, which is what an empty histogram would otherwise look
    /// like.
    #[must_use]
    pub fn report(&self) -> String {
        let mut text = format!("texture pages {}", self.pages.len());
        if self.pages.is_empty() {
            text.push_str(" (none)");
            return text;
        }
        let described: Vec<String> = self
            .pages
            .iter()
            .map(|(handle, page)| {
                let meta = page.meta();
                format!(
                    "{handle} {}x{} {} uploads {}",
                    meta.width,
                    meta.height,
                    page.classification().map_or("unclassified", Class::word),
                    page.uploads()
                )
            })
            .collect();
        text.push_str(": ");
        text.push_str(&described.join(", "));
        text
    }

    /// The page with that handle, to be changed in place.
    fn page_mut(&mut self, handle: u32) -> Option<&mut Page> {
        self.pages
            .iter_mut()
            .find(|(existing, _)| *existing == handle)
            .map(|(_, page)| page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An argb8888 image whose pixels carry the given alphas.
    fn argb(alphas: &[u8]) -> Vec<u8> {
        alphas
            .iter()
            .flat_map(|alpha| [0x10, 0x20, 0x30, *alpha])
            .collect()
    }

    #[test]
    fn packed_uploads_use_two_bytes_per_pixel() {
        for (format, value, expected) in [
            (3, 0xfc00u16, [0, 0, 255, 255]),
            (4, 0x07e0, [0, 255, 0, 255]),
            (7, 0x8abc, [204, 187, 170, 136]),
        ] {
            let mut table = PageTable::new();
            table.allocate(7, 1, 1, format).unwrap();
            assert!(table.upload(7, &value.to_le_bytes()));
            assert_eq!(table.get(7).unwrap().pixels(), expected);
        }
    }

    #[test]
    fn the_page_format_is_the_plugins_argb8888() {
        assert_eq!(FORMAT_ARGB8888, 0x06);
    }

    #[test]
    fn an_all_fractional_page_is_blended() {
        let tally = Histogram::of_argb8888(&argb(&[0x80, 0x01, 0xFE, 0x7F]));
        assert_eq!(
            tally,
            Histogram {
                transparent: 0,
                opaque: 0,
                partial: 4,
            }
        );
        assert_eq!(tally.total(), 4);
        assert_eq!(tally.classify(), Class::Blended);
        assert!(!tally.is_empty());
    }

    #[test]
    fn an_all_binary_page_is_a_cutout() {
        let tally = Histogram::of_argb8888(&argb(&[0x00, 0xFF, 0xFF, 0x00]));
        assert_eq!(tally.transparent, 2);
        assert_eq!(tally.opaque, 2);
        assert_eq!(tally.partial, 0);
        assert_eq!(tally.classify(), Class::Cutout);
    }

    #[test]
    fn a_mixed_page_is_blended_even_when_most_pixels_are_binary() {
        let mut alphas = vec![0xFF_u8; 64];
        alphas.push(0x40);
        let tally = Histogram::of_argb8888(&argb(&alphas));
        assert_eq!(tally.opaque, 64);
        assert_eq!(tally.partial, 1);
        assert_eq!(tally.classify(), Class::Blended);
    }

    #[test]
    fn an_all_zero_page_is_a_cutout_that_still_has_pixels() {
        let tally = Histogram::of_argb8888(&argb(&[0x00; 8]));
        assert_eq!(tally.transparent, 8);
        assert_eq!(tally.total(), 8);
        assert_eq!(tally.classify(), Class::Cutout);
        assert!(!tally.is_empty(), "an all-zero page still covers pixels");
    }

    #[test]
    fn a_histogram_of_no_pixels_is_empty_but_a_cutout() {
        let tally = Histogram::of_argb8888(&[]);
        assert_eq!(tally, Histogram::default());
        assert_eq!(tally.total(), 0);
        assert_eq!(tally.classify(), Class::Cutout);
        assert!(tally.is_empty());
    }

    #[test]
    fn a_single_pixel_page_tallies_once() {
        let tally = Histogram::of_argb8888(&[0x11, 0x22, 0x33, 0x44]);
        assert_eq!(tally.partial, 1);
        assert_eq!(tally.total(), 1);
        let meta = PageMeta {
            width: 1,
            height: 1,
            format: FORMAT_ARGB8888,
        };
        assert_eq!(meta.pixels(), 1);
        assert_eq!(meta.bytes(), 4);
    }

    #[test]
    fn an_incomplete_pixel_is_not_tallied() {
        // Two whole opaque pixels followed by three bytes of a third.
        let mut image = argb(&[0xFF, 0xFF]);
        image.extend_from_slice(&[0x00, 0x00, 0x40]);
        let tally = Histogram::of_argb8888(&image);
        assert_eq!(tally.opaque, 2);
        assert_eq!(tally.partial, 0);
        assert_eq!(tally.total(), 2);
        assert_eq!(tally.classify(), Class::Cutout);
    }

    #[test]
    fn allocating_a_page_stores_its_size() {
        let mut table = PageTable::new();
        assert!(table.is_empty());
        let meta = table
            .allocate(7, 64, 32, FORMAT_ARGB8888)
            .expect("a usable page");
        assert_eq!(
            meta,
            PageMeta {
                width: 64,
                height: 32,
                format: FORMAT_ARGB8888,
            }
        );
        assert_eq!(meta.pixels(), 2048);
        assert_eq!(meta.bytes(), 8192);
        let page = table.get(7).expect("the page");
        assert_eq!(page.meta(), meta);
        assert!(page.pixels().is_empty(), "nothing is uploaded yet");
        assert_eq!(page.uploads(), 0);
        assert_eq!(page.classification(), None);
        assert_eq!(table.len(), 1);
        assert!(!table.is_empty());
    }

    #[test]
    fn an_allocation_with_no_area_is_refused() {
        let mut table = PageTable::new();
        assert_eq!(table.allocate(7, 0, 32, FORMAT_ARGB8888), None);
        assert_eq!(table.allocate(7, 64, 0, FORMAT_ARGB8888), None);
        assert!(table.is_empty());
    }

    #[test]
    fn a_second_allocation_of_a_handle_is_refused() {
        let mut table = PageTable::new();
        let first = table.allocate(7, 4, 4, FORMAT_ARGB8888).expect("page");
        assert_eq!(table.allocate(7, 8, 8, FORMAT_ARGB8888), None);
        assert_eq!(table.len(), 1);
        assert_eq!(table.get(7).map(Page::meta), Some(first));
    }

    #[test]
    fn an_upload_replaces_the_earlier_pixels() {
        let mut table = PageTable::new();
        table.allocate(7, 2, 1, FORMAT_ARGB8888).expect("page");
        let first = argb(&[0x00, 0xFF]);
        assert!(table.upload(7, &first));
        let second = argb(&[0x80, 0xFF]);
        assert!(table.upload(7, &second));
        let page = table.get(7).expect("page");
        assert_eq!(page.pixels(), second.as_slice());
        assert_eq!(page.uploads(), 2);
    }

    #[test]
    fn the_first_upload_settles_the_classification() {
        let mut table = PageTable::new();
        table.allocate(7, 2, 1, FORMAT_ARGB8888).expect("page");
        assert!(table.upload(7, &argb(&[0x80, 0xFF])));
        assert_eq!(
            table.get(7).and_then(Page::classification),
            Some(Class::Blended)
        );
        // A binary upload afterwards does not reclassify the page.
        assert!(table.upload(7, &argb(&[0x00, 0xFF])));
        assert_eq!(
            table.get(7).and_then(Page::classification),
            Some(Class::Blended)
        );
        assert_eq!(table.get(7).map(Page::uploads), Some(2));
    }

    #[test]
    fn an_upload_of_the_wrong_length_is_refused() {
        let mut table = PageTable::new();
        table.allocate(7, 2, 1, FORMAT_ARGB8888).expect("page");
        assert!(!table.upload(7, &argb(&[0x00])), "one byte short");
        assert!(
            !table.upload(7, &argb(&[0x00, 0x00, 0x00])),
            "one pixel long"
        );
        let page = table.get(7).expect("page");
        assert!(page.pixels().is_empty(), "nothing was stored");
        assert_eq!(page.uploads(), 0);
        assert_eq!(page.classification(), None);
    }

    #[test]
    fn an_upload_to_an_unknown_page_is_refused() {
        let mut table = PageTable::new();
        assert!(!table.upload(9, &argb(&[0xFF])));
        assert!(table.is_empty());
    }

    #[test]
    fn freeing_a_page_forgets_it() {
        let mut table = PageTable::new();
        table.allocate(7, 4, 4, FORMAT_ARGB8888).expect("page");
        table.allocate(9, 4, 4, FORMAT_ARGB8888).expect("page");
        assert!(table.free(7));
        assert!(table.get(7).is_none());
        assert_eq!(table.len(), 1);
        assert!(!table.free(7), "a page is freed once");
    }

    #[test]
    fn clearing_the_table_drops_every_page() {
        let mut table = PageTable::new();
        table.allocate(7, 4, 4, FORMAT_ARGB8888).expect("page");
        table.allocate(9, 8, 8, FORMAT_ARGB8888).expect("page");
        table.clear();
        assert!(table.is_empty());
        assert_eq!(table.report(), "texture pages 0 (none)");
    }

    #[test]
    fn the_report_names_every_page_and_its_class() {
        let mut table = PageTable::new();
        table.allocate(7, 2, 1, FORMAT_ARGB8888).expect("page");
        table.allocate(9, 4, 4, FORMAT_ARGB8888).expect("page");
        assert!(table.upload(7, &argb(&[0x00, 0xFF])));
        let report = table.report();
        assert_eq!(report.lines().count(), 1, "the log line is one line");
        assert!(report.starts_with("texture pages 2: "), "{report}");
        assert!(report.contains("7 2x1 cutout uploads 1"), "{report}");
        assert!(report.contains("9 4x4 unclassified uploads 0"), "{report}");
    }

    #[test]
    fn the_class_words_are_stable() {
        assert_eq!(Class::Cutout.word(), "cutout");
        assert_eq!(Class::Blended.word(), "blended");
    }
}
