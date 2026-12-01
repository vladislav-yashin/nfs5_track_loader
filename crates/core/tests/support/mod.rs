//! Shared helpers for the integration tests. Plain `std` only: the workspace
//! deliberately avoids build-script and native dependencies.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nfs5_custom_tracks_core::{
    Discovery, DiscoveryOptions, MANIFEST_FILE, RECORD_STRIDE, StockCatalogue, discover,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// Temporary directory removed on drop.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("nfs5-tracks-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// A `CustomTracks` directory with helpers to create packages.
pub struct Workspace {
    _temp: TempDir,
    root: PathBuf,
}

impl Workspace {
    pub fn new() -> Self {
        let temp = TempDir::new("workspace");
        let root = temp.path().join("CustomTracks");
        fs::create_dir_all(&root).expect("custom tracks dir");
        Self { _temp: temp, root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn directory(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Creates a package with the standard resource set; `mutate` can drop
    /// entries before they are written.
    pub fn package(
        &self,
        dir_name: &str,
        id: &str,
        name: &str,
        mutate: impl FnOnce(&mut Vec<String>),
    ) -> PathBuf {
        let dir = self.directory(dir_name);
        fs::create_dir_all(&dir).expect("package dir");
        let mut files = standard_files(id);
        mutate(&mut files);
        fs::write(dir.join(MANIFEST_FILE), manifest_json(id, name)).expect("manifest");
        for file in &files {
            fs::write(dir.join(file), b"placeholder").expect("resource");
        }
        dir
    }

    /// Creates a package directory from a raw manifest document.
    pub fn package_with_manifest(&self, dir_name: &str, manifest: &str, files: &[&str]) -> PathBuf {
        let dir = self.directory(dir_name);
        fs::create_dir_all(&dir).expect("package dir");
        fs::write(dir.join(MANIFEST_FILE), manifest).expect("manifest");
        for file in files {
            fs::write(dir.join(file), b"placeholder").expect("resource");
        }
        dir
    }

    pub fn discover(&self) -> Discovery {
        discover(self.root(), &DiscoveryOptions::default())
    }
}

/// Standard resource names of a package with the given identity.
pub fn standard_files(id: &str) -> Vec<String> {
    vec![
        format!("{id}.crp"),
        format!("{id}.fsh"),
        format!("{id}.edg"),
        format!("{id}.env"),
        format!("{id}.map"),
        format!("{id}_fstart.scn"),
        format!("{id}_bstart.scn"),
        format!("{id}0.lsp"),
        format!("{id}1.lsp"),
    ]
}

/// A manifest document with the standard resources.
pub fn manifest_json(id: &str, name: &str) -> String {
    format!(
        r#"{{
  "schema": 1,
  "id": "{id}",
  "name": "{name}",
  "version": "1.0.0",
  "author": "test",
  "resources": {{
    "geometry": "{id}.crp",
    "textures": "{id}.fsh",
    "edges": "{id}.edg",
    "environment": "{id}.env",
    "map": "{id}.map",
    "start_forward": "{id}_fstart.scn",
    "start_backward": "{id}_bstart.scn",
    "racing_line_forward": "{id}0.lsp",
    "racing_line_backward": "{id}1.lsp"
  }}
}}"#
    )
}

/// A manifest document with the standard resources plus the given sky entries.
pub fn manifest_json_with_sky(id: &str, name: &str, sky: &[(&str, &str)]) -> String {
    let declared = sky
        .iter()
        .map(|(key, file)| format!("    \"{key}\": \"{file}\",\n"))
        .collect::<String>();
    format!(
        r#"{{
  "schema": 1,
  "id": "{id}",
  "name": "{name}",
  "version": "1.0.0",
  "author": "test",
  "resources": {{
{declared}    "geometry": "{id}.crp",
    "textures": "{id}.fsh",
    "edges": "{id}.edg",
    "environment": "{id}.env",
    "map": "{id}.map",
    "start_forward": "{id}_fstart.scn",
    "start_backward": "{id}_bstart.scn",
    "racing_line_forward": "{id}0.lsp",
    "racing_line_backward": "{id}1.lsp"
  }}
}}"#
    )
}

/// A catalog containing a single circuit record.
pub fn stock_with(stem: &str, name: &str) -> StockCatalogue {
    let mut record = vec![0_u8; RECORD_STRIDE];
    record[0x08..0x08 + stem.len()].copy_from_slice(stem.as_bytes());
    record[0x30..0x30 + name.len()].copy_from_slice(name.as_bytes());
    StockCatalogue::from_bytes("fixture", &record).expect("catalogue")
}
