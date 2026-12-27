//! TOML configuration reader.
//!
//! The loader accepts an optional `nfs5_track_loader.toml` next to `Porsche.exe`.
//! Known keys are validated individually so invalid values do not discard other
//! valid settings. Unknown keys and tables are ignored for forward compatibility.

use std::path::Path;

use crate::render::calls;

/// Configuration file name next to the executable.
pub const FILE_NAME: &str = "nfs5_track_loader.toml";

/// Renderer plug-in the accelerated path expects, as the engine loads it.
pub const DEFAULT_PLUGIN: &str = "dx11z.dll";

/// Loader settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// When false the loader only logs and installs nothing.
    pub enabled: bool,
    /// Request a fixed 48 MiB native track arena in the verified game build.
    pub expanded_track_arena: bool,
    /// Same scale as NFS5 Enhanced: `0` trace, `1` info, `2` warnings, `3` errors, `4` silent.
    pub log_level: u8,
    /// When false the catalogue and circuit-list injection stays off.
    pub inject_catalogue: bool,
    /// When false the accelerated rendering path is not installed at all.
    pub accelerate_rendering: bool,
    /// Which page the accelerated path draws through its own pipeline.
    pub acceleration_page: calls::Selection,
    /// When true the material state traffic of the session is written out.
    pub material_trace: bool,
    /// Enables the bounded, observation-only pre-gather trace.
    pub pre_gather_trace: bool,
    /// Opt in to the verified narrow native screen projection SIMD path.
    pub native_projection_simd: bool,
    /// Test-only-in-purpose: visually replace only a complete verified queue.
    pub stock_vertex_preview: bool,
    /// A bounded preview before driver append; never enabled by default.
    pub stock_vertex_before_append: bool,
    /// Samples wall time in the unmodified renderer paths without the detailed gather trace.
    pub native_mesh_profile: bool,
    pub render_diagnostics: bool,
    /// Compare a bounded sample of native queue writes without replacing them.
    pub native_append_shadow: bool,
    /// Opt in to the experimentally verified native queue fast path.
    pub native_append_fast: bool,
    /// Compare stock and accelerated rendering in alternating time windows.
    pub native_append_ab: bool,
    /// Renderer plug-in the accelerated path waits for.
    pub renderer_plugin: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            expanded_track_arena: true,
            log_level: 1,
            inject_catalogue: true,
            // Opt in only while visual fidelity and performance are unverified.
            accelerate_rendering: true,
            acceleration_page: calls::Selection::All,
            material_trace: false,
            pre_gather_trace: false,
            native_projection_simd: false,
            stock_vertex_preview: false,
            stock_vertex_before_append: false,
            native_mesh_profile: false,
            render_diagnostics: false,
            native_append_shadow: false,
            native_append_fast: false,
            native_append_ab: false,
            renderer_plugin: DEFAULT_PLUGIN.to_owned(),
        }
    }
}

impl Config {
    /// Reads the configuration file, falling back to defaults.
    #[must_use]
    pub fn load(root: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(root.join(FILE_NAME)) else {
            return Self::default();
        };
        Self::parse(&text)
    }

    /// Parses TOML configuration text, falling back to defaults on a syntax error.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let Ok(document) = text.parse::<toml::Table>() else {
            return Self::default();
        };
        let mut config = Self::default();

        if let Some(loader) = document.get("loader").and_then(toml::Value::as_table) {
            set_bool(loader, "enabled", &mut config.enabled);
            set_bool(
                loader,
                "expanded_track_arena",
                &mut config.expanded_track_arena,
            );
            if let Some(level) = loader.get("log_level").and_then(toml::Value::as_integer) {
                config.log_level = u8::try_from(level.clamp(0, 4)).unwrap_or(config.log_level);
            }
            set_bool(loader, "inject_catalogue", &mut config.inject_catalogue);
        }

        if let Some(renderer) = document.get("renderer").and_then(toml::Value::as_table) {
            set_bool(
                renderer,
                "accelerate_rendering",
                &mut config.accelerate_rendering,
            );
            match renderer.get("acceleration_page") {
                Some(toml::Value::String(value)) if value.trim().eq_ignore_ascii_case("auto") => {
                    config.acceleration_page = calls::Selection::parse(value);
                }
                Some(toml::Value::Integer(value)) => {
                    if let Ok(page) = u32::try_from(*value) {
                        config.acceleration_page = calls::Selection::Handle(page);
                    }
                }
                _ => {}
            }
            if let Some(plugin) = renderer
                .get("renderer_plugin")
                .and_then(toml::Value::as_str)
                .filter(|value| !value.is_empty())
            {
                config.renderer_plugin = plugin.to_owned();
            }
            set_bool(
                renderer,
                "render_diagnostics",
                &mut config.render_diagnostics,
            );
            set_bool(renderer, "material_trace", &mut config.material_trace);
            set_bool(renderer, "pre_gather_trace", &mut config.pre_gather_trace);
            set_bool(
                renderer,
                "native_projection_simd",
                &mut config.native_projection_simd,
            );
            set_bool(
                renderer,
                "stock_vertex_preview",
                &mut config.stock_vertex_preview,
            );
            set_bool(
                renderer,
                "stock_vertex_before_append",
                &mut config.stock_vertex_before_append,
            );
            set_bool(
                renderer,
                "native_mesh_profile",
                &mut config.native_mesh_profile,
            );
            set_bool(
                renderer,
                "native_append_shadow",
                &mut config.native_append_shadow,
            );
            set_bool(
                renderer,
                "native_append_fast",
                &mut config.native_append_fast,
            );
            set_bool(renderer, "native_append_ab", &mut config.native_append_ab);
        }

        config
    }
}

fn set_bool(table: &toml::Table, key: &str, target: &mut bool) {
    if let Some(value) = table.get(key).and_then(toml::Value::as_bool) {
        *target = value;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    static NEXT_TEMP_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let sequence = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("nfs5-config-{}-{sequence}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn expected_defaults() -> Config {
        Config {
            enabled: true,
            expanded_track_arena: true,
            log_level: 1,
            inject_catalogue: true,
            accelerate_rendering: true,
            acceleration_page: calls::Selection::All,
            material_trace: false,
            pre_gather_trace: false,
            native_projection_simd: false,
            stock_vertex_preview: false,
            stock_vertex_before_append: false,
            native_mesh_profile: false,
            render_diagnostics: false,
            native_append_shadow: false,
            native_append_fast: false,
            native_append_ab: false,
            renderer_plugin: DEFAULT_PLUGIN.to_owned(),
        }
    }

    #[test]
    fn defaults_are_used_for_an_empty_document() {
        assert_eq!(Config::default(), expected_defaults());
        assert_eq!(Config::parse(""), expected_defaults());
        assert_eq!(Config::parse("# comment only\n"), expected_defaults());
    }

    #[test]
    fn the_example_toml_matches_the_defaults() {
        let text = include_str!("../../../examples/nfs5_track_loader.toml");
        let table = text.parse::<toml::Table>().unwrap();
        assert_eq!(
            table["loader"]["expanded_track_arena"].as_bool(),
            Some(true)
        );
        assert_eq!(
            table["renderer"]["accelerate_rendering"].as_bool(),
            Some(true)
        );
        assert_eq!(Config::parse(text), expected_defaults());
    }

    #[test]
    fn documentation_toml_examples_are_valid() {
        let documents = [
            include_str!("../../../README.md"),
            include_str!("../../../docs/rendering-acceptance.md"),
            include_str!("../../../docs/release-notes.md"),
        ];
        let mut readme_blocks = 0;
        for (index, document) in documents.into_iter().enumerate() {
            for block in document.split("```toml").skip(1) {
                let (text, _) = block.split_once("```").expect("closing TOML fence");
                text.parse::<toml::Table>()
                    .expect("valid TOML documentation example");
                if index == 0 {
                    assert_eq!(Config::parse(text), expected_defaults());
                    readme_blocks += 1;
                }
            }
        }
        assert_eq!(readme_blocks, 1, "README configuration example");
    }

    #[test]
    fn reads_every_supported_key() {
        let config = Config::parse(
            r#"
[loader]
enabled = false
expanded_track_arena = false
log_level = 3
inject_catalogue = false

[renderer]
accelerate_rendering = false
acceleration_page = 42
renderer_plugin = "dx7z.dll"
render_diagnostics = true
material_trace = true
pre_gather_trace = true
native_projection_simd = true
stock_vertex_preview = true
stock_vertex_before_append = true
native_mesh_profile = true
native_append_shadow = true
native_append_fast = true
native_append_ab = true
"#,
        );

        assert_eq!(
            config,
            Config {
                enabled: false,
                expanded_track_arena: false,
                log_level: 3,
                inject_catalogue: false,
                accelerate_rendering: false,
                acceleration_page: calls::Selection::Handle(42),
                material_trace: true,
                pre_gather_trace: true,
                native_projection_simd: true,
                stock_vertex_preview: true,
                stock_vertex_before_append: true,
                native_mesh_profile: true,
                render_diagnostics: true,
                native_append_shadow: true,
                native_append_fast: true,
                native_append_ab: true,
                renderer_plugin: "dx7z.dll".to_owned(),
            }
        );
    }

    #[test]
    fn omitted_keys_keep_their_defaults() {
        let config =
            Config::parse("[loader]\nlog_level = 0\n\n[renderer]\nmaterial_trace = true\n");
        assert_eq!(
            config,
            Config {
                log_level: 0,
                material_trace: true,
                ..expected_defaults()
            }
        );
    }

    #[test]
    fn clamps_the_log_level_to_the_supported_range() {
        for (value, expected) in [(-8, 0), (0, 0), (4, 4), (9, 4)] {
            let text = format!("[loader]\nlog_level = {value}\n");
            assert_eq!(
                Config::parse(&text).log_level,
                expected,
                "log_level = {value}"
            );
        }
    }

    #[test]
    fn accepts_automatic_and_numeric_acceleration_pages() {
        for value in ["auto", "AUTO", " auto "] {
            let text = format!("[renderer]\nacceleration_page = \"{value}\"\n");
            assert_eq!(
                Config::parse(&text).acceleration_page,
                calls::Selection::All
            );
        }
        assert_eq!(
            Config::parse("[renderer]\nacceleration_page = 42\n").acceleration_page,
            calls::Selection::Handle(42)
        );
        assert_eq!(
            Config::parse("[renderer]\nacceleration_page = 4294967295\n").acceleration_page,
            calls::Selection::Handle(u32::MAX)
        );
    }

    #[test]
    fn invalid_acceleration_pages_fall_back_to_automatic() {
        for value in ["\"nonsense\"", "\"42\"", "-1", "4294967296"] {
            let text = format!("[renderer]\nacceleration_page = {value}\n");
            assert_eq!(
                Config::parse(&text).acceleration_page,
                calls::Selection::All,
                "acceleration_page = {value}"
            );
        }
    }

    #[test]
    fn wrong_types_keep_every_setting_at_its_default() {
        let config = Config::parse(
            r#"
[loader]
enabled = "yes"
expanded_track_arena = 1
log_level = true
inject_catalogue = "false"

[renderer]
accelerate_rendering = 1
acceleration_page = true
renderer_plugin = 42
render_diagnostics = "true"
material_trace = 1
pre_gather_trace = "true"
native_projection_simd = 0
stock_vertex_preview = "false"
stock_vertex_before_append = 1
native_mesh_profile = "true"
native_append_shadow = 0
native_append_fast = "true"
native_append_ab = 1
"#,
        );
        assert_eq!(config, expected_defaults());
        assert_eq!(
            Config::parse("loader = true\nrenderer = \"invalid\"\n"),
            expected_defaults()
        );
    }

    #[test]
    fn invalid_values_do_not_block_other_valid_settings() {
        let config = Config::parse(
            r#"
[loader]
enabled = "yes"
log_level = 3

[renderer]
acceleration_page = "nonsense"
renderer_plugin = ""
material_trace = true
"#,
        );
        assert_eq!(
            config,
            Config {
                log_level: 3,
                material_trace: true,
                ..expected_defaults()
            }
        );
    }

    #[test]
    fn malformed_toml_falls_back_to_all_defaults() {
        let config = Config::parse(
            "[loader]\nenabled = false\nlog_level = 3\n[renderer\nmaterial_trace = true\n",
        );
        assert_eq!(config, expected_defaults());
    }

    #[test]
    fn ignores_unknown_keys_tables_and_legacy_names() {
        let config = Config::parse(
            r#"
Enabled = false
LogLevel = 4

[Loader]
enabled = false
log_level = 4

[loader]
Enabled = false
LogLevel = 4
log_level = 2
unknown_key = "ignored"

[renderer]
AccelerateRendering = true
RenderDiagnostics = true
material_trace = true
unknown_key = 42

[Unknown]
enabled = false
material_trace = false
"#,
        );
        assert_eq!(
            config,
            Config {
                log_level: 2,
                material_trace: true,
                ..expected_defaults()
            }
        );
    }

    #[test]
    fn load_reads_only_the_toml_file() {
        assert_eq!(FILE_NAME, "nfs5_track_loader.toml");
        let temp = TempDir::new();
        assert_eq!(Config::load(temp.path()), expected_defaults());

        fs::write(
            temp.path().join("nfs5_track_loader.ini"),
            "Enabled=0\nLogLevel=4\n",
        )
        .expect("legacy INI");
        assert_eq!(Config::load(temp.path()), expected_defaults());

        fs::write(
            temp.path().join("nfs5_track_loader.toml"),
            "[loader]\nenabled = false\nlog_level = 3\n",
        )
        .expect("TOML config");
        assert_eq!(
            Config::load(temp.path()),
            Config {
                enabled: false,
                log_level: 3,
                ..expected_defaults()
            }
        );
    }
}
