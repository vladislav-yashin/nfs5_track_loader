//! Catalogue records.
//!
//! The engine keeps one 1192-byte record per circuit (`0x4A8`), both in the
//! installation catalogue and in the per-profile copy. The loader builds the same
//! records for its packages so the front end can list and resolve them.

use crate::manifest::TrackType;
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
const CIRCUIT_FLAG: std::ops::Range<usize> = 0x6E..0x70;

/// Builds one catalogue record.
///
/// The display name is copied into the three name fields, the eight result slots
/// are emptied the way the engine empties them, and the category flags stay zero
/// so the record is not treated as a special event circuit.
#[must_use]
pub fn encode_record(number: u16, title: u16, stem: &str, name: &str) -> Vec<u8> {
    encode_record_with_type(number, title, stem, name, TrackType::Sprint)
}

/// Builds a catalogue record with the package's declared track type.
#[must_use]
pub fn encode_record_with_type(
    number: u16,
    title: u16,
    stem: &str,
    name: &str,
    track_type: TrackType,
) -> Vec<u8> {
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
    let circuit = u16::from(track_type == TrackType::Circuit);
    record[CIRCUIT_FLAG].copy_from_slice(&circuit.to_le_bytes());

    for slot in 0..SLOT_COUNT {
        let base = SLOT_FIRST + slot * SLOT_STRIDE;
        record[base..base + 3].copy_from_slice(b"n/a");
        record[base + SLOT_TIME..base + SLOT_TIME + 4]
            .copy_from_slice(&SLOT_EMPTY_TIME.to_le_bytes());
        debug_assert!(base + SLOT_NAME + SLOT_CAR <= RECORD_STRIDE);
    }

    record
}

/// Select registrations absent from the loaded profile. Discovery has already
/// rejected duplicate package IDs. The menu still needs the full package list.
#[must_use]
pub fn missing_catalogue_records<'a>(catalogue: &[u8], packages: &'a [Vec<u8>]) -> Vec<&'a [u8]> {
    let rows = catalogue.as_chunks::<RECORD_STRIDE>().0;
    packages
        .iter()
        .map(Vec::as_slice)
        .filter(|record| record.len() == RECORD_STRIDE)
        .filter(|record| {
            let stem = resource_stem(record);
            !stem.is_empty()
                && !rows
                    .iter()
                    .any(|row| resource_stem(row).eq_ignore_ascii_case(stem))
        })
        .collect()
}

/// Updates the type word in loaded records belonging to the installed packages.
/// Earlier registrations can use another title or numeric ID for the same stem.
pub fn refresh_catalogue_track_types(catalogue: &mut [u8], packages: &[Vec<u8>]) -> usize {
    let mut updated = 0;
    for row in catalogue.as_chunks_mut::<RECORD_STRIDE>().0 {
        let stem = resource_stem(row);
        if stem.is_empty() {
            continue;
        }
        let Some(package) = packages.iter().find(|record| {
            record.len() == RECORD_STRIDE && resource_stem(record).eq_ignore_ascii_case(stem)
        }) else {
            continue;
        };
        if row[CIRCUIT_FLAG] != package[CIRCUIT_FLAG] {
            row[CIRCUIT_FLAG].copy_from_slice(&package[CIRCUIT_FLAG]);
            updated += 1;
        }
    }
    updated
}

fn resource_stem(record: &[u8]) -> &[u8] {
    let field = &record[0x08..0x08 + STEM_RANGE];
    let end = field
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(field.len());
    &field[..end]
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

/// The front-end string ids one package owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelIds {
    /// Id stored in the record's `+0x04` field and read by the circuit list.
    pub title: u16,
    /// Selector label, always [`SELECTOR_OFFSET`] above the title.
    pub selector: u16,
}

/// Front-end ids reserved for one package: its title, its selector and the ids
/// between them.
pub const LABEL_SPAN: u16 = SELECTOR_OFFSET + 1;

/// Lowest front-end id a package label may use.
///
/// The by-id lookup answers every front-end string from the loaded packs, so a
/// package label must stay clear of the ids those packs already answer, not only
/// of the catalogue's track titles. The clean installation's `festrings.loc`
/// (608 224 bytes) indexes ids up to 24 215 and carries the part, car, tournament
/// and career strings; 24 257 is the lowest id above that table and the id the
/// editor's verified registration wrote.
pub const FIRST_PACKAGE_TITLE: u16 = 24_257;

/// Plans the label ids of `count` packages starting at `first_title`.
///
/// Every package owns a [`LABEL_SPAN`]-wide block so that no package's title can
/// become another package's selector. Packages that no longer fit below the id
/// ceiling are left out; the caller reports them instead of reusing an id.
/// Callers pass at least [`FIRST_PACKAGE_TITLE`], raised past any id the
/// installation's own catalogue records already use.
#[must_use]
pub fn plan_labels(first_title: u16, count: usize) -> Vec<LabelIds> {
    let mut plan = Vec::with_capacity(count);
    let mut title = first_title;
    while plan.len() < count {
        let Some(selector) = title.checked_add(SELECTOR_OFFSET) else {
            break;
        };
        plan.push(LabelIds { title, selector });
        match selector.checked_add(1) {
            Some(next) => title = next,
            None => break,
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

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
        assert_eq!(&record[CIRCUIT_FLAG], &[0, 0]);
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
    fn existing_duplicates_and_times_survive_registration_of_a_new_package() {
        let mut old = encode_record(3, 5, "Demo_Track", "Old Name");
        old[SLOT_FIRST + SLOT_TIME..SLOT_FIRST + SLOT_TIME + 4]
            .copy_from_slice(&7654_u32.to_le_bytes());
        let duplicate = encode_record(4, 6, "DEMO_TRACK", "Another Name");
        let original = [old, duplicate].concat();
        let packages = [
            encode_record(7, 9, "demo_track", "New Title"),
            encode_record(3, 5, "demo", "New Track"),
        ];
        let mut catalogue = original.clone();
        let pending = missing_catalogue_records(&catalogue, &packages);
        assert_eq!(pending, [packages[1].as_slice()]);
        for record in pending {
            catalogue.extend_from_slice(record);
        }
        assert_eq!(&catalogue[..original.len()], &original);
        assert!(missing_catalogue_records(&catalogue, &packages).is_empty());
    }

    #[test]
    fn fresh_registrations_are_added_in_discovery_order_only_once() {
        let mut catalogue = encode_record(1, 2, "stock", "Stock");
        let packages = [
            encode_record(2, 20, "a", "First"),
            encode_record(3, 30, "b", "Second"),
        ];
        let pending = missing_catalogue_records(&catalogue, &packages);
        assert_eq!(pending, [packages[0].as_slice(), packages[1].as_slice()]);
        catalogue.extend(pending.concat());
        assert!(missing_catalogue_records(&catalogue, &packages).is_empty());
    }

    #[test]
    fn refreshes_case_insensitive_saved_stems_and_preserves_every_other_byte() {
        let mut old = encode_record(3, 5, "demo_track", "Demo Track");
        old[SLOT_FIRST + SLOT_TIME..SLOT_FIRST + SLOT_TIME + 4]
            .copy_from_slice(&7654_u32.to_le_bytes());
        let duplicate = encode_record(4, 6, "Demo_Track", "Older Title");
        let unrelated = encode_record(3, 8, "other_track", "Other Track");
        let mut catalogue = [old.clone(), duplicate.clone(), unrelated.clone()].concat();
        let circuit = encode_record_with_type(7, 9, "demo_track", "New Title", TrackType::Circuit);
        assert_eq!(&circuit[CIRCUIT_FLAG], &[1, 0]);
        assert_eq!(refresh_catalogue_track_types(&mut catalogue, &[circuit]), 2);

        let mut first = old.clone();
        first[CIRCUIT_FLAG].copy_from_slice(&[1, 0]);
        let mut second = duplicate.clone();
        second[CIRCUIT_FLAG].copy_from_slice(&[1, 0]);
        assert_eq!(catalogue, [first, second, unrelated.clone()].concat());

        let sprint = encode_record_with_type(7, 9, "demo_track", "New Title", TrackType::Sprint);
        assert_eq!(refresh_catalogue_track_types(&mut catalogue, &[sprint]), 2);
        assert_eq!(catalogue, [old, duplicate, unrelated].concat());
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

    #[test]
    fn plans_a_title_and_selector_pair_per_package() {
        let plan = plan_labels(1_000, 3);
        assert_eq!(
            plan,
            [
                LabelIds {
                    title: 1_000,
                    selector: 1_000 + SELECTOR_OFFSET
                },
                LabelIds {
                    title: 1_000 + LABEL_SPAN,
                    selector: 1_000 + LABEL_SPAN + SELECTOR_OFFSET
                },
                LabelIds {
                    title: 1_000 + 2 * LABEL_SPAN,
                    selector: 1_000 + 2 * LABEL_SPAN + SELECTOR_OFFSET
                },
            ]
        );
    }

    #[test]
    fn never_lets_a_package_title_reach_another_packages_selector() {
        let plan = plan_labels(1_000, 256);
        assert_eq!(plan.len(), 256);
        let mut ids = BTreeSet::new();
        for labels in &plan {
            assert!(
                ids.insert(labels.title),
                "title {} is allocated twice",
                labels.title
            );
            assert!(
                ids.insert(labels.selector),
                "selector {} is allocated twice",
                labels.selector
            );
        }
    }

    #[test]
    fn stops_at_the_end_of_the_id_space() {
        let plan = plan_labels(u16::MAX - SELECTOR_OFFSET, 4);
        assert_eq!(
            plan,
            [LabelIds {
                title: u16::MAX - SELECTOR_OFFSET,
                selector: u16::MAX
            }]
        );
        assert!(plan_labels(u16::MAX - 1, 1).is_empty());
    }

    #[test]
    fn plans_nothing_for_no_packages() {
        assert!(plan_labels(1_000, 0).is_empty());
    }

    #[test]
    fn package_labels_start_above_the_front_end_strings() {
        // Highest id the clean installation's `festrings.loc` indexes; the part,
        // car, tournament and career strings are answered below it.
        let front_end_max_id: u16 = 24_215;
        let plan = plan_labels(FIRST_PACKAGE_TITLE, 1);
        assert!(plan[0].title > front_end_max_id);
        assert!(plan[0].selector > front_end_max_id);
    }
}
