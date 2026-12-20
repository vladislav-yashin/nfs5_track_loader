//! Minimal configuration reader.
//!
//! The loader accepts an optional `nfs5_track_loader.ini` next to `Porsche.exe`.
//! The parser is deliberately small: sections are ignored, comments start with
//! `;` or `#`, and unknown keys are tolerated so an older loader keeps working
//! with a newer file.

use std::path::Path;

use crate::render::calls;

/// Configuration file name next to the executable.
pub const FILE_NAME: &str = "nfs5_track_loader.ini";

/// Renderer plug-in the accelerated path expects, as the engine loads it.
pub const DEFAULT_PLUGIN: &str = "dx11z.dll";

/// Loader settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// When false the loader only logs and installs nothing.
    pub enabled: bool,
    /// Opt in to a fixed 28 MiB native track arena in the verified game build.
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
            expanded_track_arena: false,
            log_level: 1,
            inject_catalogue: true,
            // Opt in only while visual fidelity and performance are unverified.
            accelerate_rendering: false,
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

    /// Parses configuration text.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut config = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty()
                || line.starts_with(';')
                || line.starts_with('#')
                || line.starts_with('[')
            {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "enabled" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.enabled = enabled;
                    }
                }
                "expandedtrackarena" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.expanded_track_arena = enabled;
                    }
                }
                "loglevel" => {
                    if let Ok(level) = value.parse::<u8>() {
                        config.log_level = level.min(4);
                    }
                }
                "injectcatalogue" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.inject_catalogue = enabled;
                    }
                }
                "acceleraterendering" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.accelerate_rendering = enabled;
                    }
                }
                "accelerationpage" => {
                    config.acceleration_page = calls::Selection::parse(value);
                }
                "materialtrace" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.material_trace = enabled;
                    }
                }
                "pregathertrace" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.pre_gather_trace = enabled;
                    }
                }
                "nativeprojectionsimd" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.native_projection_simd = enabled;
                    }
                }
                "stockvertexpreview" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.stock_vertex_preview = enabled;
                    }
                }
                "stockvertexbeforeappend" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.stock_vertex_before_append = enabled;
                    }
                }
                "renderdiagnostics" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.render_diagnostics = enabled;
                    }
                }
                "nativemeshprofile" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.native_mesh_profile = enabled;
                    }
                }
                "nativeappendshadow" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.native_append_shadow = enabled;
                    }
                }
                "nativeappendfast" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.native_append_fast = enabled;
                    }
                }
                "nativeappendab" => {
                    if let Some(enabled) = parse_bool(value) {
                        config.native_append_ab = enabled;
                    }
                }
                "rendererplugin" if !value.is_empty() => {
                    config.renderer_plugin = value.to_owned();
                }
                _ => {}
            }
        }
        config
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_used_without_a_file() {
        let config = Config::default();
        assert!(config.enabled);
        assert_eq!(config.log_level, 1);
        assert!(
            !config.accelerate_rendering,
            "experimental acceleration must not run by default"
        );
        assert_eq!(config.acceleration_page, calls::Selection::All);
        assert!(
            !config.material_trace,
            "the trace is a diagnostic, not a default"
        );
        assert_eq!(config.renderer_plugin, DEFAULT_PLUGIN);
        assert!(!config.pre_gather_trace);
        assert!(!config.native_mesh_profile);
        assert!(!config.render_diagnostics);
        assert!(Config::parse("RenderDiagnostics=1").render_diagnostics);
        assert!(!Config::parse("RenderDiagnostics=0").render_diagnostics);
        assert!(!config.native_append_shadow);
        assert!(Config::parse("NativeAppendShadow = on").native_append_shadow);
        assert!(Config::parse("NativeMeshProfile = on").native_mesh_profile);
        assert!(Config::parse("PreGatherTrace = on").pre_gather_trace);
        assert!(!config.stock_vertex_preview);
        assert!(!config.stock_vertex_before_append);
        assert!(Config::parse("StockVertexBeforeAppend = 1").stock_vertex_before_append);
        assert!(Config::parse("StockVertexPreview = 1").stock_vertex_preview);
    }

    #[test]
    fn reads_the_acceleration_switches() {
        let config = Config::parse(
            "AccelerateRendering = 0\nAccelerationPage = 42\nMaterialTrace = 1\n\
             RendererPlugin = dx7z.dll\n",
        );
        assert!(!config.accelerate_rendering);
        assert!(Config::parse("AccelerateRendering = 1").accelerate_rendering);
        assert!(!Config::parse("AccelerateRendering = invalid").accelerate_rendering);
        assert_eq!(config.acceleration_page, calls::Selection::Handle(42));
        assert!(config.material_trace);
        assert_eq!(config.renderer_plugin, "dx7z.dll");
    }

    #[test]
    fn the_page_selection_falls_back_to_automatic() {
        assert_eq!(
            Config::parse("AccelerationPage = auto").acceleration_page,
            calls::Selection::All
        );
        assert_eq!(
            Config::parse("AccelerationPage = nonsense").acceleration_page,
            calls::Selection::All
        );
    }

    #[test]
    fn reads_the_supported_keys() {
        let config =
            Config::parse("; comment\n[Loader]\nEnabled = no\nLogLevel = 3\nUnknown = 1\n");
        assert!(!config.enabled);
        assert_eq!(config.log_level, 3);
    }

    #[test]
    fn reads_the_arena_switch() {
        assert!(!Config::default().expanded_track_arena);
        assert!(Config::parse("ExpandedTrackArena = on").expanded_track_arena);
        assert!(!Config::parse("ExpandedTrackArena = 28").expanded_track_arena);
        assert!(
            !Config::parse("ExpandedTrackArena = 1\nExpandedTrackArena = off").expanded_track_arena
        );
    }

    #[test]
    fn reads_the_catalogue_switch() {
        assert!(Config::default().inject_catalogue);
        assert!(!Config::parse("InjectCatalogue = 0").inject_catalogue);
    }

    #[test]
    fn clamps_the_log_level() {
        assert_eq!(Config::parse("LogLevel = 9").log_level, 4);
    }

    #[test]
    fn the_example_ini_matches_the_defaults() {
        let text = include_str!("../../../examples/nfs5_track_loader.ini");
        assert_eq!(Config::parse(text), Config::default());
    }

    #[test]
    fn ignores_broken_lines() {
        let config = Config::parse("garbage\nEnabled = maybe\n");
        assert!(config.enabled);
        assert_eq!(config.log_level, 1);
    }
}
