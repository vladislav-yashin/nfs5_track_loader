use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::diagnostic::{Diagnostic, codes};
use crate::manifest::{Manifest, is_package_resource_name};

/// Manifest file name inside a package directory.
pub const MANIFEST_FILE: &str = "manifest.json";

/// A validated package rooted at `root`.
#[derive(Debug, Clone)]
pub struct Package {
    root: PathBuf,
    manifest: Manifest,
    /// Lower-cased file name to on-disk path.
    files: BTreeMap<String, PathBuf>,
    warnings: Vec<Diagnostic>,
}

impl Package {
    /// Package directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Parsed manifest.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Stable package identity, also the engine resource stem.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    /// Name shown in the circuit list.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    /// Findings that keep the package usable.
    #[must_use]
    pub fn warnings(&self) -> &[Diagnostic] {
        &self.warnings
    }

    /// Sets the discovery warnings; used by [`crate::discover`].
    pub(crate) fn set_warnings(&mut self, warnings: Vec<Diagnostic>) {
        self.warnings = warnings;
    }

    /// Every file the loader may serve, sorted by lower-cased name.
    pub fn files(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.files
            .iter()
            .map(|(name, path)| (name.as_str(), path.as_path()))
    }

    /// Number of served files.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Resolves a file name the engine requested to a packaged file.
    ///
    /// The lookup is case-insensitive and only accepts a bare file name, so a
    /// request can never escape the package directory.
    #[must_use]
    pub fn resolve(&self, requested: &str) -> Option<&Path> {
        if requested.is_empty()
            || requested
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
        {
            return None;
        }
        self.files
            .get(&requested.to_ascii_lowercase())
            .map(PathBuf::as_path)
    }
}

/// Reads and validates one package directory.
///
/// Returns every finding when the package is unusable, so an author sees all
/// problems in one run instead of one per attempt.
pub fn load_package(root: &Path) -> Result<Package, Vec<Diagnostic>> {
    let label = root.to_string_lossy().into_owned();
    let manifest_path = root.join(MANIFEST_FILE);

    match fs::metadata(&manifest_path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(vec![Diagnostic::error(
                codes::MANIFEST_UNREADABLE,
                &label,
                format!("{MANIFEST_FILE} is not a regular file"),
            )]);
        }
        Err(_) => {
            return Err(vec![Diagnostic::error(
                codes::MANIFEST_MISSING,
                &label,
                format!("{MANIFEST_FILE} is missing from the package directory"),
            )]);
        }
    }

    let json = match fs::read_to_string(&manifest_path) {
        Ok(json) => json,
        Err(error) => {
            return Err(vec![Diagnostic::error(
                codes::MANIFEST_UNREADABLE,
                &label,
                format!("{MANIFEST_FILE} could not be read: {error}"),
            )]);
        }
    };

    let manifest = Manifest::parse(&label, &json).map_err(|error| vec![error])?;
    let mut findings = manifest.validate(&label);
    if findings.iter().any(Diagnostic::is_error) {
        return Err(findings);
    }

    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            return Err(vec![Diagnostic::error(
                codes::PACKAGE_UNREADABLE,
                &label,
                format!("package directory could not be listed: {error}"),
            )]);
        }
    };

    let mut directory_files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        directory_files
            .entry(name.to_ascii_lowercase())
            .or_insert(path);
    }

    let mut served = BTreeMap::new();
    for (kind, name) in manifest.resources.declared() {
        match directory_files.get(&name.to_ascii_lowercase()) {
            Some(path) => {
                served.insert(name.to_ascii_lowercase(), path.clone());
            }
            None => findings.push(
                Diagnostic::error(
                    codes::MISSING_RESOURCE,
                    &label,
                    format!(
                        "required resource '{name}' for '{}' is not present in the package",
                        kind.key()
                    ),
                )
                .with_field(kind.key())
                .with_resource(name),
            ),
        }
    }

    for (lower_name, path) in &directory_files {
        if is_package_resource_name(&manifest.id, lower_name) {
            served
                .entry(lower_name.clone())
                .or_insert_with(|| path.clone());
        }
    }

    if findings.iter().any(Diagnostic::is_error) {
        return Err(findings);
    }

    Ok(Package {
        root: root.to_path_buf(),
        manifest,
        files: served,
        warnings: Vec::new(),
    })
}
