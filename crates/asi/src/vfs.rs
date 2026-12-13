//! Virtual file layer.
//!
//! The engine opens every track resource as `GameData\Track\<stem>.<ext>` and
//! never asks whether the file belongs to a package. The layer rewrites those
//! names to the package directory, keeps every other request untouched and can
//! log what the engine asks for.

#[cfg(target_arch = "x86")]
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use nfs5_custom_tracks_core::{Package, ResourceKind, is_package_resource_name};

/// Directories whose activity is logged in trace mode.
const TRACK_DIR: &str = "gamedata\\track\\";
/// Racing lines live one directory deeper, below [`TRACK_DIR`].
const RACER_WORK_DIR: &str = "racer\\work\\";
/// Sky resources are loaded from `GameData\Track\Sky\<stem>.<ext>`.
const SKY_DIR: &str = "sky\\";
const CATALOGUE_PATHS: [&str; 2] = ["fedata\\data\\nfs5.trk", "savedata\\nfs5.trk"];

/// Kind of request, used for trace output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestKind {
    /// A resource below `GameData\Track`.
    Track,
    /// The circuit catalogue, either installation or save side.
    Catalogue,
    /// Anything else.
    Other,
}

impl RequestKind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            RequestKind::Track => "track",
            RequestKind::Catalogue => "catalogue",
            RequestKind::Other => "other",
        }
    }
}

/// A resolved request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Serve the file from this package path.
    Package(String, PathBuf),
    /// Leave the request untouched.
    PassThrough(RequestKind),
}

/// Packages and the game root the layer matches against.
#[derive(Debug)]
pub struct VirtualFiles {
    root: String,
    packages: Vec<PackageEntry>,
}

#[derive(Debug)]
struct PackageEntry {
    id: String,
    package: Package,
    #[cfg(target_arch = "x86")]
    render_paths: Option<RenderPaths>,
}

#[cfg(target_arch = "x86")]
#[derive(Debug)]
pub(crate) struct RenderPaths {
    pub geometry: Vec<u16>,
    pub textures: Vec<u16>,
}

#[cfg(target_arch = "x86")]
impl RenderPaths {
    fn new(package: &Package) -> Option<Self> {
        let manifest = package.manifest();
        if !manifest.accelerate_rendering {
            return None;
        }
        let wide_path = |name| {
            let path = package.resolve(name)?;
            Some(path.as_os_str().encode_wide().chain([0]).collect())
        };
        Some(Self {
            geometry: wide_path(&manifest.resources.geometry)?,
            textures: wide_path(&manifest.resources.textures)?,
        })
    }
}

impl VirtualFiles {
    /// Creates the layer for a game root and its installed packages.
    #[must_use]
    pub fn new(root: &Path, packages: Vec<Package>) -> Self {
        Self {
            root: fold_text(&root.to_string_lossy()),
            packages: packages
                .into_iter()
                .map(|package| PackageEntry {
                    id: package.id().to_ascii_lowercase(),
                    #[cfg(target_arch = "x86")]
                    render_paths: RenderPaths::new(&package),
                    package,
                })
                .collect(),
        }
    }

    /// Package count served by the layer.
    #[must_use]
    pub fn len(&self) -> usize {
        self.packages.len()
    }

    #[cfg(target_arch = "x86")]
    pub(crate) fn render_index(&self, id: &str) -> Option<usize> {
        self.packages
            .iter()
            .position(|entry| entry.id == id && entry.render_paths.is_some())
    }

    #[cfg(target_arch = "x86")]
    pub(crate) fn render_paths(&self, index: usize) -> Option<&RenderPaths> {
        self.packages.get(index)?.render_paths.as_ref()
    }

    #[cfg(target_arch = "x86")]
    pub(crate) fn permits_texture_view(&self, id: &str, path: &Path) -> bool {
        self.packages.iter().any(|entry| {
            entry.id == id
                && entry.render_paths.is_some()
                && entry
                    .package
                    .resolve(&entry.package.manifest().resources.textures)
                    == Some(path)
        })
    }

    /// `.crp` names the engine's track scan must see, with their sizes.
    ///
    /// The scan matches catalogue records against the files it finds, so a
    /// package that is not present in the installation directory has to appear
    /// here as well.
    #[must_use]
    pub fn crp_files(&self) -> Vec<(String, u32)> {
        let mut files = Vec::new();
        for entry in &self.packages {
            let name = format!("{}.crp", entry.id);
            let Some(path) = entry.package.resolve(&name) else {
                continue;
            };
            let size = std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
            files.push((name, u32::try_from(size).unwrap_or(u32::MAX)));
        }
        files
    }

    /// Classifies and resolves one requested path.
    #[must_use]
    pub fn resolve(&self, requested: &str) -> Resolution {
        let Some(relative) = self.relative(requested) else {
            return Resolution::PassThrough(RequestKind::Other);
        };

        if CATALOGUE_PATHS.iter().any(|path| relative == *path) {
            return Resolution::PassThrough(RequestKind::Catalogue);
        }

        let Some(file) = relative.strip_prefix(TRACK_DIR) else {
            return Resolution::PassThrough(RequestKind::Other);
        };
        // The engine reads the racing line as `GameData\Track\racer\work\<stem><0|1>.lsp` and the
        // sky files as `GameData\Track\Sky\<stem>.<ext>`, so the subdirectory is stripped before
        // the bare-name rules apply.
        let file = file.strip_prefix(RACER_WORK_DIR).unwrap_or(file);
        let (file, sky) = match file.strip_prefix(SKY_DIR) {
            Some(file) => (file, true),
            None => (file, false),
        };
        if file.is_empty() || file.contains('\\') || file.contains(':') {
            return Resolution::PassThrough(RequestKind::Other);
        }
        if sky {
            return self.resolve_sky(file);
        }

        for entry in &self.packages {
            if is_package_resource_name(&entry.id, file)
                && let Some(path) = entry.package.resolve(file)
            {
                return Resolution::Package(entry.id.clone(), path.to_path_buf());
            }
        }
        Resolution::PassThrough(RequestKind::Track)
    }

    /// Resolves a `GameData\Track\Sky\<stem>.<ext>` request.
    ///
    /// The three sky files are package resources of their own, so the layer serves the file the
    /// manifest declares for the requested kind instead of the file of the same name: `<id>.fsh`
    /// is the circuit's texture archive, not its sky. Only the three sky extensions and the
    /// package's own stem match, so a stock sky (`Sky\alps.fsh`) and a package without a sky group
    /// fall through to the installation, where the engine's `default.*` sky applies.
    fn resolve_sky(&self, file: &str) -> Resolution {
        let Some((stem, extension)) = file.rsplit_once('.') else {
            return Resolution::PassThrough(RequestKind::Track);
        };
        let Some(kind) = ResourceKind::SKY_GROUP
            .into_iter()
            .find(|kind| kind.extension().eq_ignore_ascii_case(extension))
        else {
            return Resolution::PassThrough(RequestKind::Track);
        };
        for entry in &self.packages {
            if entry.id != stem {
                continue;
            }
            let Some(name) = entry.package.manifest().resources.get(kind) else {
                continue;
            };
            if let Some(path) = entry.package.resolve(name) {
                return Resolution::Package(entry.id.clone(), path.to_path_buf());
            }
        }
        Resolution::PassThrough(RequestKind::Track)
    }

    /// Folds a requested path to a game-relative lower-case name.
    ///
    /// Absolute paths are accepted only inside the game root; rooted paths
    /// outside it and network shares never match, so the layer cannot be used to
    /// read an unrelated file.
    fn relative(&self, requested: &str) -> Option<String> {
        let folded = fold_text(requested);
        let folded = folded.split('\\').collect::<Vec<_>>();
        let absolute = requested.get(1..2) == Some(":");
        if absolute {
            let full = folded.join("\\");
            let rest = full.strip_prefix(&self.root)?;
            return Some(rest.trim_start_matches('\\').to_owned());
        }
        if requested.starts_with('\\') || requested.starts_with('/') {
            return None;
        }
        Some(folded.join("\\").trim_start_matches(".\\").to_owned())
    }
}

fn fold_text(value: &str) -> String {
    let mut folded = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '/' => folded.push('\\'),
            '\\' => folded.push('\\'),
            other => folded.extend(other.to_lowercase()),
        }
    }
    while folded.starts_with(".\\") {
        folded.drain(..2);
    }
    folded
}

#[cfg(test)]
mod tests {
    use super::*;
    use nfs5_custom_tracks_core::load_package;

    static NEXT_WORKSPACE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn workspace() -> (std::path::PathBuf, std::path::PathBuf) {
        workspace_with_sky(true)
    }

    /// A package directory whose optional sky group is declared when `sky` is set.
    fn workspace_with_sky(sky: bool) -> (std::path::PathBuf, std::path::PathBuf) {
        let sequence = NEXT_WORKSPACE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("nfs5-vfs-{}-{sequence}", std::process::id()));
        let package_dir = root.join("CustomTracks").join("demo_track");
        std::fs::create_dir_all(&package_dir).expect("package dir");
        let sky_resources = if sky {
            ",\n    \"sky_textures\": \"demo_track_sky.fsh\",\
             \n    \"sky_geometry\": \"demo_track_sky.bin\",\
             \n    \"sky_config\": \"demo_track_sky.txt\""
        } else {
            ""
        };
        let manifest = format!(
            r#"{{
  "schema": 1,
  "id": "demo_track",
  "name": "Demo Track",
  "resources": {{
    "geometry": "demo_track.crp",
    "textures": "demo_track.fsh",
    "edges": "demo_track.edg",
    "environment": "demo_track.env",
    "map": "demo_track.map",
    "start_forward": "demo_track_fstart.scn",
    "start_backward": "demo_track_bstart.scn",
    "racing_line_forward": "demo_track0.lsp",
    "racing_line_backward": "demo_track1.lsp"{sky_resources}
  }}
}}"#
        );
        std::fs::write(package_dir.join("manifest.json"), manifest).expect("manifest");
        for name in [
            "demo_track.crp",
            "demo_track.fsh",
            "demo_track.edg",
            "demo_track.env",
            "demo_track.map",
            "demo_track_fstart.scn",
            "demo_track_bstart.scn",
            "demo_track0.lsp",
            "demo_track1.lsp",
            "demo_track_sky.fsh",
            "demo_track_sky.bin",
            "demo_track_sky.txt",
        ] {
            std::fs::write(package_dir.join(name), b"placeholder").expect("resource");
        }
        (root, package_dir)
    }

    #[test]
    fn redirects_package_resources_only() {
        let (root, package_dir) = workspace();
        let package = load_package(&package_dir).expect("package");
        let files = VirtualFiles::new(&root, vec![package]);

        assert!(matches!(
            files.resolve("GameData\\Track\\demo_track.crp"),
            Resolution::Package(_, _)
        ));
        assert!(matches!(
            files.resolve("gamedata/track/DEMO_TRACK_FSTART.SCN"),
            Resolution::Package(_, _)
        ));
        assert_eq!(
            files.resolve("GameData\\Track\\coastal.crp"),
            Resolution::PassThrough(RequestKind::Track)
        );
        assert_eq!(
            files.resolve("FEData\\Data\\nfs5.trk"),
            Resolution::PassThrough(RequestKind::Catalogue)
        );
        assert_eq!(
            files.resolve("GameData\\Cars\\nfs5.car"),
            Resolution::PassThrough(RequestKind::Other)
        );
    }

    #[test]
    fn accepts_absolute_paths_inside_the_game_only() {
        let (root, package_dir) = workspace();
        let package = load_package(&package_dir).expect("package");
        let files = VirtualFiles::new(&root, vec![package]);

        let absolute = root.join("GameData").join("Track").join("demo_track.fsh");
        assert!(matches!(
            files.resolve(&absolute.to_string_lossy()),
            Resolution::Package(_, _)
        ));
        assert_eq!(
            files.resolve("C:\\Windows\\GameData\\Track\\demo_track.fsh"),
            Resolution::PassThrough(RequestKind::Other)
        );
        assert_eq!(
            files.resolve("\\\\server\\share\\demo_track.fsh"),
            Resolution::PassThrough(RequestKind::Other)
        );
    }

    #[test]
    fn serves_the_racing_line_of_the_package_only() {
        let (root, package_dir) = workspace();
        let package = load_package(&package_dir).expect("package");
        let files = VirtualFiles::new(&root, vec![package]);

        let forward = files.resolve(".\\gamedata\\track\\racer\\work\\DEMO_TRACK0.LSP");
        assert!(
            matches!(&forward, Resolution::Package(id, path) if id == "demo_track"
                && path.ends_with("demo_track0.lsp")),
            "{forward:?}"
        );
        let backward = files.resolve("GameData\\Track\\Racer\\Work\\demo_track1.lsp");
        assert!(
            matches!(&backward, Resolution::Package(_, path) if path.ends_with("demo_track1.lsp")),
            "{backward:?}"
        );
        assert_eq!(
            files.resolve("GameData\\Track\\racer\\work\\coastal0.lsp"),
            Resolution::PassThrough(RequestKind::Track)
        );
        assert_eq!(
            files.resolve("GameData\\Track\\racer\\work\\demo_track_other0.lsp"),
            Resolution::PassThrough(RequestKind::Track)
        );
    }

    #[test]
    fn serves_the_sky_files_of_the_package_only() {
        let (root, package_dir) = workspace();
        let package = load_package(&package_dir).expect("package");
        let files = VirtualFiles::new(&root, vec![package]);

        // The request carries the engine's own stem names, the package stores the
        // files under the `_sky` suffix, so the file is picked by its role: `.fsh`
        // is `sky_textures`, `.bin` is `sky_geometry`, `.txt` is `sky_config`.
        let textures = files.resolve(".\\gamedata\\track\\Sky\\DEMO_TRACK.FSH");
        assert!(
            matches!(&textures, Resolution::Package(id, path) if id == "demo_track"
                && path.ends_with("demo_track_sky.fsh")),
            "{textures:?}"
        );
        for (requested, expected) in [
            ("GameData\\Track\\Sky\\demo_track.bin", "demo_track_sky.bin"),
            ("GameData\\Track\\Sky\\DEMO_TRACK.TXT", "demo_track_sky.txt"),
        ] {
            let resolved = files.resolve(requested);
            assert!(
                matches!(&resolved, Resolution::Package(_, path) if path.ends_with(expected)),
                "{requested}: {resolved:?}"
            );
        }
        assert_eq!(
            files.resolve("GameData\\Track\\Sky\\alps.fsh"),
            Resolution::PassThrough(RequestKind::Track)
        );
        assert_eq!(
            files.resolve("GameData\\Track\\Sky\\demo_track.edg"),
            Resolution::PassThrough(RequestKind::Track)
        );
        assert_eq!(
            files.resolve(".\\gamedata\\track\\sky\\..\\..\\x"),
            Resolution::PassThrough(RequestKind::Other)
        );
    }

    #[test]
    fn a_package_without_a_sky_group_leaves_the_sky_request_alone() {
        let (root, package_dir) = workspace_with_sky(false);
        let package = load_package(&package_dir).expect("package");
        let files = VirtualFiles::new(&root, vec![package]);

        // `<id>.fsh` is the circuit's texture archive, so the sky request must not
        // pick it up when the package declares no sky group.
        assert_eq!(
            files.resolve("GameData\\Track\\Sky\\demo_track.fsh"),
            Resolution::PassThrough(RequestKind::Track)
        );
    }

    #[test]
    fn unknown_package_file_falls_back_to_the_installation() {
        let (root, package_dir) = workspace();
        let package = load_package(&package_dir).expect("package");
        let files = VirtualFiles::new(&root, vec![package]);

        assert_eq!(
            files.resolve("GameData\\Track\\demo_track_missing.bin"),
            Resolution::PassThrough(RequestKind::Track)
        );
    }
}
