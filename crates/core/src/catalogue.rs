//! Catalogue records.
//!
//! The engine keeps one 1192-byte record per circuit (`0x4A8`), both in the
//! installation catalogue and in the per-profile copy. The loader builds the same
//! records for its packages so the front end can list and resolve them.

use crate::stock::{RECORD_STRIDE, StockCatalogue};

/// Front-end string id offset used for the circuit selector.
pub const SELECTOR_OFFSET: u16 = 0x28;
const STEM_RANGE: usize = 32;
const NAME_RANGE: usize = 20;
const SLOT_FIRST: usize = 0x1B0;
const SLOT_STRIDE: usize = 0x4C;
const SLOT_COUNT: usize = 8;
const SLOT_NAME: usize = 20;
const SLOT_CAR: usize = 52;
const SLOT_TIME: usize = 0x48;
const SLOT_EMPTY_TIME: u32 = 359_999;
const CATEGORY_FLAGS: usize = 0x6C;

/// Builds one catalogue record.
///
/// The display name is copied into the three name fields, the eight result slots
/// are emptied the way the engine empties them, and the category flags stay zero
/// so the record is not treated as a special event circuit.
#[must_use]
pub fn encode_record(number: u16, title: u16, stem: &str, name: &str) -> Vec<u8> {
    let mut record = vec![0_u8; RECORD_STRIDE];
    record[0..4].copy_from_slice(&u32::from(number).to_le_bytes());
    record[4..8].copy_from_slice(&u32::from(title).to_le_bytes());

    let stem = stem.as_bytes();
    let stem_len = stem.len().min(STEM_RANGE - 1);
    record[0x08..0x08 + stem_len].copy_from_slice(&stem[..stem_len]);

    let name = name.as_bytes();
    let name_len = name.len().min(NAME_RANGE - 1);
    for offset in [0x30, 0x44, 0x58] {
        record[offset..offset + name_len].copy_from_slice(&name[..name_len]);
    }

    record[CATEGORY_FLAGS..CATEGORY_FLAGS + 2].copy_from_slice(&0_u16.to_le_bytes());

    for slot in 0..SLOT_COUNT {
        let base = SLOT_FIRST + slot * SLOT_STRIDE;
        record[base..base + 3].copy_from_slice(b"n/a");
        record[base + SLOT_TIME..base + SLOT_TIME + 4]
            .copy_from_slice(&SLOT_EMPTY_TIME.to_le_bytes());
        debug_assert!(base + SLOT_NAME + SLOT_CAR <= RECORD_STRIDE);
    }

    record
}

/// Lowest numeric id not used by the installation.
///
/// The engine compares the low word of the field, so ids are allocated below
/// `i16::MAX` like the editor does.
#[must_use]
pub fn next_free_number(catalogue: &StockCatalogue) -> u16 {
    let mut number = 1_u16;
    while number < i16::MAX as u16 && catalogue.contains_number(number) {
        number += 1;
    }
    number
}

/// Lowest front-end string id above the installation's own ids.
///
/// The selector entry uses [`SELECTOR_OFFSET`] above the title, so the pair is
/// skipped together.
#[must_use]
pub fn next_free_title(catalogue: &StockCatalogue) -> u16 {
    let mut title = catalogue.max_title().saturating_add(1);
    while title < u16::MAX - SELECTOR_OFFSET
        && (catalogue.contains_title(title) || catalogue.contains_title(title + SELECTOR_OFFSET))
    {
        title += 1;
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue(records: &[(u16, u16, &str, &str)]) -> StockCatalogue {
        let mut bytes = Vec::new();
        for (number, title, stem, name) in records {
            let mut record = encode_record(*number, *title, stem, name);
            record[0x30..0x44].fill(0);
            record[0x30..0x30 + name.len()].copy_from_slice(name.as_bytes());
            bytes.extend_from_slice(&record);
        }
        StockCatalogue::from_bytes("fixture", &bytes).expect("catalogue")
    }

    #[test]
    fn writes_the_fields_the_engine_reads() {
        let record = encode_record(7, 320, "demo_track", "Demo Track");
        assert_eq!(record.len(), RECORD_STRIDE);
        assert_eq!(u32::from_le_bytes(record[0..4].try_into().unwrap()), 7);
        assert_eq!(u32::from_le_bytes(record[4..8].try_into().unwrap()), 320);
        assert_eq!(&record[0x08..0x12], b"demo_track");
        assert_eq!(&record[0x30..0x3A], b"Demo Track");
        assert_eq!(&record[0x44..0x4E], b"Demo Track");
        assert_eq!(&record[0x58..0x62], b"Demo Track");
        assert_eq!(&record[0x6C..0x6E], &[0, 0]);
        assert_eq!(&record[SLOT_FIRST..SLOT_FIRST + 3], b"n/a");
        assert_eq!(
            u32::from_le_bytes(
                record[SLOT_FIRST + SLOT_TIME..SLOT_FIRST + SLOT_TIME + 4]
                    .try_into()
                    .unwrap()
            ),
            SLOT_EMPTY_TIME
        );
    }

    #[test]
    fn truncates_long_fields_without_panicking() {
        let name = "n".repeat(40);
        let record = encode_record(1, 1, "abcdefghijklmnopqrstuvwxyz0123456789", &name);
        assert_eq!(record.len(), RECORD_STRIDE);
        assert_eq!(record[0x08 + STEM_RANGE - 1], 0);
        assert_eq!(record[0x30 + NAME_RANGE - 1], 0);
    }

    #[test]
    fn allocates_the_first_free_number() {
        let catalogue = catalogue(&[(1, 300, "a", "A"), (2, 301, "b", "B"), (4, 302, "c", "C")]);
        assert_eq!(next_free_number(&catalogue), 3);
    }

    #[test]
    fn allocates_a_title_above_the_installation() {
        let catalogue = catalogue(&[(1, 300, "a", "A"), (2, 315, "b", "B")]);
        assert_eq!(next_free_title(&catalogue), 316);
    }
}
