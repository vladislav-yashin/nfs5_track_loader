use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::diagnostic::{Diagnostic, codes};
use crate::package::{Package, load_package};
use crate::stock::StockCatalogue;

/// Inputs for [`discover`] beyond the package root.
#[derive(Default)]
pub struct DiscoveryOptions<'a> {
    /// Identities already used by the installation, when a catalog is available.
    pub stock: Option<&'a StockCatalogue>,
}

/// Packages rejected during discovery, with every finding for the directory.
#[derive(Debug, Clone)]
pub struct RejectedPackage {
    /// Package directory as it appeared on disk.
    pub directory: String,
    /// Stable package identity when the manifest was readable.
    pub package: Option<String>,
    /// Findings that excluded the package.
    pub diagnostics: Vec<Diagnostic>,
}

/// Outcome of scanning `CustomTracks/`.
#[derive(Debug, Default)]
pub struct Discovery {
    /// Usable packages, sorted by directory name.
    pub packages: Vec<Package>,
    /// Directories that were excluded, sorted by directory name.
    pub rejected: Vec<RejectedPackage>,
}

impl Discovery {
    /// `true` when every directory was rejected or nothing is installed.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        !self.rejected.is_empty()
    }

    /// Findings attached to accepted packages.
    pub fn warnings(&self) -> impl Iterator<Item = &Diagnostic> {
        self.packages.iter().flat_map(|package| package.warnings())
    }

    /// Every error finding, accepted or not.
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.rejected
            .iter()
            .flat_map(|rejected| rejected.diagnostics.iter())
            .filter(|diagnostic| diagnostic.is_error())
    }

    /// Package by identity, case-insensitive.
    #[must_use]
    pub fn package(&self, id: &str) -> Option<&Package> {
        self.packages
            .iter()
            .find(|package| package.id().eq_ignore_ascii_case(id))
    }
}

/// Scans a `CustomTracks` directory.
///
/// A missing directory is not an error: it means no package is installed.
/// Every other problem is attributed to the package directory it came from, so
/// one broken package never hides a valid sibling.
#[must_use]
pub fn discover(root: &Path, options: &DiscoveryOptions<'_>) -> Discovery {
    let mut discovery = Discovery::default();
    let Ok(entries) = fs::read_dir(root) else {
        return discovery;
    };

    let mut directories: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.path())
        .collect();
    directories.sort();

    let mut accepted: BTreeMap<String, String> = BTreeMap::new();

    for directory in directories {
        let label = directory.to_string_lossy().into_owned();
        match load_package(&directory) {
            Ok(mut package) => {
                let key = package.id().to_ascii_lowercase();

                if let Some(previous) = accepted.get(&key) {
                    discovery.rejected.push(RejectedPackage {
                        directory: label.clone(),
                        package: Some(package.id().to_owned()),
                        diagnostics: vec![
                            Diagnostic::error(
                                codes::DUPLICATE_PACKAGE_ID,
                                &label,
                                format!(
                                    "package id '{}' is already provided by '{previous}'",
                                    package.id()
                                ),
                            )
                            .with_package(package.id()),
                        ],
                    });
                    continue;
                }

                if let Some(stock) = options.stock
                    && stock.contains_stem(package.id())
                {
                    discovery.rejected.push(RejectedPackage {
                        directory: label.clone(),
                        package: Some(package.id().to_owned()),
                        diagnostics: vec![
                            Diagnostic::error(
                                codes::STOCK_ID_CONFLICT,
                                &label,
                                format!(
                                    "package id '{}' is already used by a built-in circuit",
                                    package.id()
                                ),
                            )
                            .with_package(package.id())
                            .with_field("id"),
                        ],
                    });
                    continue;
                }

                let mut warnings = package.warnings().to_vec();
                if let Some(stock) = options.stock
                    && stock.contains_name(package.name())
                {
                    warnings.push(
                        Diagnostic::warning(
                            codes::DUPLICATE_DISPLAY_NAME,
                            &label,
                            format!(
                                "display name '{}' is also used by a built-in circuit; the list will show both",
                                package.name()
                            ),
                        )
                        .with_package(package.id())
                        .with_field("name"),
                    );
                }
                package.set_warnings(warnings);

                accepted.insert(key, label);
                discovery.packages.push(package);
            }
            Err(diagnostics) => {
                let package = diagnostics
                    .iter()
                    .find_map(|diagnostic| diagnostic.package.clone());
                discovery.rejected.push(RejectedPackage {
                    directory: label,
                    package,
                    diagnostics,
                });
            }
        }
    }

    discovery
}
