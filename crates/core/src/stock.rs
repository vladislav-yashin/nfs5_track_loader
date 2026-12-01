use std::collections::BTreeSet;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::diagnostic::{Diagnostic, codes};

/// Catalog record stride, verified against the USA v3.5 executable.
pub const RECORD_STRIDE: usize = 0x4A8;
const STEM_RANGE: Range<usize> = 0x08..0x30;
const NAME_RANGE: Range<usize> = 0x30..0x44;

/// Identities that already belong to the installation.
#[derive(Debug, Clone, Default)]
pub struct StockCatalogue {
    stems: BTreeSet<String>,
    names: BTreeSet<String>,
    numbers: BTreeSet<u16>,
    titles: BTreeSet<u16>,
    max_title: u16,
    count: usize,
}

impl StockCatalogue {
    /// Parses a catalog file image.
    ///
    /// The layout is the record stride and the two string fields only; this is
    /// enough to detect identity conflicts without depending on an external
    /// format implementation.
    pub fn from_bytes(directory: &str, bytes: &[u8]) -> Result<Self, Diagnostic> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(RECORD_STRIDE) {
            return Err(Diagnostic::error(
                codes::CATALOGUE_INVALID,
                directory,
                format!(
                    "the catalog is {} bytes, which is not a multiple of the {RECORD_STRIDE}-byte record",
                    bytes.len()
                ),
            ));
        }

        let mut catalogue = Self::default();
        let (records, _) = bytes.as_chunks::<RECORD_STRIDE>();
        for record in records {
            if let Some(stem) = ascii_field(record, STEM_RANGE) {
                catalogue.stems.insert(stem.to_ascii_lowercase());
            }
            if let Some(name) = ascii_field(record, NAME_RANGE) {
                catalogue.names.insert(name.to_ascii_lowercase());
            }
            if let Some(word) = record.get(0..4) {
                let number = u32::from_le_bytes(word.try_into().expect("four bytes")) as u16;
                catalogue.numbers.insert(number);
            }
            if let Some(word) = record.get(4..8) {
                let title = u32::from_le_bytes(word.try_into().expect("four bytes")) as u16;
                catalogue.titles.insert(title);
                catalogue.max_title = catalogue.max_title.max(title);
            }
            catalogue.count += 1;
        }
        Ok(catalogue)
    }

    /// Reads a catalog file.
    pub fn load(path: &Path) -> Result<Self, Diagnostic> {
        let label = path.to_string_lossy().into_owned();
        let bytes = fs::read(path).map_err(|error| {
            Diagnostic::error(
                codes::CATALOGUE_UNREADABLE,
                &label,
                format!("the catalog could not be read: {error}"),
            )
        })?;
        Self::from_bytes(&label, &bytes)
    }

    /// `true` when the installation already uses the resource stem.
    #[must_use]
    pub fn contains_stem(&self, stem: &str) -> bool {
        self.stems.contains(&stem.to_ascii_lowercase())
    }

    /// `true` when the installation already uses the display name.
    #[must_use]
    pub fn contains_name(&self, name: &str) -> bool {
        self.names.contains(&name.to_ascii_lowercase())
    }

    /// `true` when the installation already uses the numeric id.
    #[must_use]
    pub fn contains_number(&self, number: u16) -> bool {
        self.numbers.contains(&number)
    }

    /// `true` when the installation already uses the front-end string id.
    #[must_use]
    pub fn contains_title(&self, title: u16) -> bool {
        self.titles.contains(&title)
    }

    /// Highest front-end string id in the catalogue.
    #[must_use]
    pub fn max_title(&self) -> u16 {
        self.max_title
    }

    /// Number of parsed records.
    #[must_use]
    pub fn len(&self) -> usize {
        self.count
    }

    /// `true` when the catalog has no records.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Every stock resource stem, lower-cased.
    pub fn stems(&self) -> impl Iterator<Item = &str> {
        self.stems.iter().map(String::as_str)
    }
}

fn ascii_field(record: &[u8], range: Range<usize>) -> Option<String> {
    let field = record.get(range)?;
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    let text: String = field[..end]
        .iter()
        .map(|b| {
            if b.is_ascii_graphic() {
                *b as char
            } else {
                '?'
            }
        })
        .collect();
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

/// Finds the stock catalog inside a game installation.
///
/// The engine's directory names are matched case-insensitively because Windows
/// installations are inconsistent about the case of `FEData/Data`.
#[must_use]
pub fn locate_catalogue(game_root: &Path) -> Option<PathBuf> {
    let fedata = find_child(game_root, "FEData")?;
    let data = find_child(&fedata, "Data")?;
    find_child(&data, "nfs5.trk")
}

fn find_child(directory: &Path, wanted: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(directory).ok()?;
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(wanted))
        {
            return Some(entry.path());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(stem: &str, name: &str) -> Vec<u8> {
        let mut record = vec![0_u8; RECORD_STRIDE];
        record[0x08..0x08 + stem.len()].copy_from_slice(stem.as_bytes());
        record[0x30..0x30 + name.len()].copy_from_slice(name.as_bytes());
        record
    }

    #[test]
    fn parses_ids_and_names() {
        let bytes = [record("coastal", "Coastal"), record("Forest", "Forest")].concat();
        let catalogue = StockCatalogue::from_bytes("fixture", &bytes).unwrap();
        assert_eq!(catalogue.len(), 2);
        assert!(catalogue.contains_stem("COASTAL"));
        assert!(catalogue.contains_name("forest"));
        assert!(!catalogue.contains_stem("brands_hatch_indy"));
    }

    #[test]
    fn rejects_a_truncated_catalogue() {
        let bytes = record("coastal", "Coastal");
        let error = StockCatalogue::from_bytes("fixture", &bytes[..bytes.len() - 1])
            .expect_err("truncated catalog must be rejected");
        assert_eq!(error.code, codes::CATALOGUE_INVALID);
    }

    #[test]
    fn rejects_an_empty_catalogue() {
        let error =
            StockCatalogue::from_bytes("fixture", &[]).expect_err("empty catalog must be rejected");
        assert_eq!(error.code, codes::CATALOGUE_INVALID);
    }
}
