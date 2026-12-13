use serde::Deserialize;

use crate::diagnostic::{Diagnostic, codes};

/// Manifest schema understood by this loader.
pub const SCHEMA_VERSION: u32 = 1;
/// The engine stores the resource stem in a 32-byte field and the display name in
/// a 20-byte field of the catalog record, so 19 visible characters is the limit.
pub const MAX_ID_LEN: usize = 19;
/// See [`MAX_ID_LEN`]: the display name shares the same 20-byte field as the stem.
pub const MAX_NAME_LEN: usize = 19;
/// Informational package version, not interpreted by the engine.
pub const MAX_VERSION_LEN: usize = 32;
/// Informational author string.
pub const MAX_AUTHOR_LEN: usize = 64;
/// Upper bound for a single packaged file name.
pub const MAX_RESOURCE_NAME_LEN: usize = 96;

/// Declared resources of a package, keyed by their role.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resources {
    /// Circuit geometry, `<id>.crp`.
    pub geometry: String,
    /// Track texture archive, `<id>.fsh`.
    pub textures: String,
    /// Collision edges, `<id>.edg`.
    pub edges: String,
    /// Environment settings, `<id>.env`.
    pub environment: String,
    /// Top-view map, `<id>.map`.
    pub map: String,
    /// Optional camera scene, `<id>_cameras.scn`.
    #[serde(default)]
    pub cameras: Option<String>,
    /// Start scene used for the forward direction, `<id>_fstart.scn`.
    pub start_forward: String,
    /// Start scene used for the backward direction, `<id>_bstart.scn`.
    pub start_backward: String,
    /// Racing line used for the forward direction, `<id>0.lsp`.
    pub racing_line_forward: String,
    /// Racing line used for the backward direction, `<id>1.lsp`.
    pub racing_line_backward: String,
    /// Optional sky texture archive, served as the engine's
    /// `GameData\Track\Sky\<id>.fsh`; the editor stages `<id>_sky.fsh`.
    #[serde(default)]
    pub sky_textures: Option<String>,
    /// Optional sky geometry, served as `GameData\Track\Sky\<id>.bin`; the
    /// editor stages `<id>_sky.bin`.
    #[serde(default)]
    pub sky_geometry: Option<String>,
    /// Optional sky layer configuration, served as
    /// `GameData\Track\Sky\<id>.txt`; the editor stages `<id>_sky.txt`.
    #[serde(default)]
    pub sky_config: Option<String>,
}

/// Package roles a resource can fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Geometry,
    Textures,
    Edges,
    Environment,
    Map,
    Cameras,
    StartForward,
    StartBackward,
    RacingLineForward,
    RacingLineBackward,
    SkyTextures,
    SkyGeometry,
    SkyConfig,
}

impl ResourceKind {
    /// Every role, required first.
    pub const ALL: [ResourceKind; 13] = [
        ResourceKind::Geometry,
        ResourceKind::Textures,
        ResourceKind::Edges,
        ResourceKind::Environment,
        ResourceKind::Map,
        ResourceKind::StartForward,
        ResourceKind::StartBackward,
        ResourceKind::RacingLineForward,
        ResourceKind::RacingLineBackward,
        ResourceKind::Cameras,
        ResourceKind::SkyTextures,
        ResourceKind::SkyGeometry,
        ResourceKind::SkyConfig,
    ];

    /// The sky group the engine loads beside the circuit. The members are
    /// optional but only as a group: see [`Resources::sky_group`].
    pub const SKY_GROUP: [ResourceKind; 3] = [
        ResourceKind::SkyTextures,
        ResourceKind::SkyGeometry,
        ResourceKind::SkyConfig,
    ];

    /// Manifest key of the role.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            ResourceKind::Geometry => "geometry",
            ResourceKind::Textures => "textures",
            ResourceKind::Edges => "edges",
            ResourceKind::Environment => "environment",
            ResourceKind::Map => "map",
            ResourceKind::Cameras => "cameras",
            ResourceKind::StartForward => "start_forward",
            ResourceKind::StartBackward => "start_backward",
            ResourceKind::RacingLineForward => "racing_line_forward",
            ResourceKind::RacingLineBackward => "racing_line_backward",
            ResourceKind::SkyTextures => "sky_textures",
            ResourceKind::SkyGeometry => "sky_geometry",
            ResourceKind::SkyConfig => "sky_config",
        }
    }

    /// Expected file extension, without the dot.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            ResourceKind::Geometry => "crp",
            ResourceKind::Textures | ResourceKind::SkyTextures => "fsh",
            ResourceKind::Edges => "edg",
            ResourceKind::Environment => "env",
            ResourceKind::Map => "map",
            ResourceKind::SkyGeometry => "bin",
            ResourceKind::SkyConfig => "txt",
            ResourceKind::RacingLineForward | ResourceKind::RacingLineBackward => "lsp",
            ResourceKind::Cameras | ResourceKind::StartForward | ResourceKind::StartBackward => {
                "scn"
            }
        }
    }

    /// `true` when the package cannot run without the role.
    #[must_use]
    pub fn is_required(self) -> bool {
        !matches!(
            self,
            ResourceKind::Cameras
                | ResourceKind::SkyTextures
                | ResourceKind::SkyGeometry
                | ResourceKind::SkyConfig
        )
    }
}

impl Resources {
    /// Resolves a role to its declared file name.
    #[must_use]
    pub fn get(&self, kind: ResourceKind) -> Option<&str> {
        match kind {
            ResourceKind::Geometry => Some(&self.geometry),
            ResourceKind::Textures => Some(&self.textures),
            ResourceKind::Edges => Some(&self.edges),
            ResourceKind::Environment => Some(&self.environment),
            ResourceKind::Map => Some(&self.map),
            ResourceKind::Cameras => self.cameras.as_deref(),
            ResourceKind::StartForward => Some(&self.start_forward),
            ResourceKind::StartBackward => Some(&self.start_backward),
            ResourceKind::RacingLineForward => Some(&self.racing_line_forward),
            ResourceKind::RacingLineBackward => Some(&self.racing_line_backward),
            ResourceKind::SkyTextures => self.sky_textures.as_deref(),
            ResourceKind::SkyGeometry => self.sky_geometry.as_deref(),
            ResourceKind::SkyConfig => self.sky_config.as_deref(),
        }
    }

    /// Splits the sky group into its declared and its missing members.
    ///
    /// The engine loads the three sky files together, so the group is valid in
    /// exactly two states: fully declared or not declared at all.
    #[must_use]
    pub fn sky_group(&self) -> (Vec<ResourceKind>, Vec<ResourceKind>) {
        ResourceKind::SKY_GROUP
            .into_iter()
            .partition(|kind| self.get(*kind).is_some())
    }

    /// Iterates the declared roles in [`ResourceKind::ALL`] order.
    pub fn declared(&self) -> impl Iterator<Item = (ResourceKind, &str)> {
        ResourceKind::ALL
            .into_iter()
            .filter_map(move |kind| self.get(kind).map(|name| (kind, name)))
    }
}

/// Race format advertised to the game's catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackType {
    /// Point-to-point race. The game uses one lap.
    #[default]
    Sprint,
    /// Closed circuit with the game's lap controls.
    Circuit,
}

fn deserialize_track_type<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<TrackType, D::Error> {
    TrackType::deserialize(deserializer)
        .map_err(|error| serde::de::Error::custom(format_args!("invalid track_type ({error})")))
}

fn default_accelerate_rendering() -> bool {
    true
}

fn deserialize_accelerate_rendering<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    bool::deserialize(deserializer).map_err(|error| {
        serde::de::Error::custom(format_args!("invalid accelerate_rendering ({error})"))
    })
}

/// Package manifest, version [`SCHEMA_VERSION`].
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    /// Stable identity; also the resource stem the engine sees.
    pub id: String,
    /// Name shown in the circuit list.
    pub name: String,
    /// Imported as Sprint when absent from a schema 1 package.
    #[serde(default, deserialize_with = "deserialize_track_type")]
    pub track_type: TrackType,
    /// Allows accelerated rendering when the backend supports the package.
    #[serde(
        default = "default_accelerate_rendering",
        deserialize_with = "deserialize_accelerate_rendering"
    )]
    pub accelerate_rendering: bool,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    pub resources: Resources,
}

impl Manifest {
    /// Parses a manifest document. Structural problems are reported as
    /// `manifest_invalid_json`, including unknown fields, so a typo never
    /// silently drops a declared resource.
    pub fn parse(directory: &str, json: &str) -> Result<Self, Diagnostic> {
        // Windows editors commonly save UTF-8 with a byte order mark.
        let json = json.strip_prefix('\u{feff}').unwrap_or(json);
        serde_json::from_str(json).map_err(|error| {
            Diagnostic::error(
                codes::MANIFEST_INVALID_JSON,
                directory,
                format!("manifest.json is not a valid schema {SCHEMA_VERSION} document: {error}"),
            )
        })
    }

    /// Validates identity, display metadata and declared references.
    ///
    /// Resource existence is checked by [`crate::load_package`], which owns the
    /// package directory listing.
    #[must_use]
    pub fn validate(&self, directory: &str) -> Vec<Diagnostic> {
        let mut findings = Vec::new();

        if self.schema != SCHEMA_VERSION {
            findings.push(Diagnostic::error(
                codes::UNSUPPORTED_SCHEMA,
                directory,
                format!(
                    "manifest schema {} is not supported, this loader accepts schema {SCHEMA_VERSION}",
                    self.schema
                ),
            ));
        }

        if let Err(reason) = validate_id(&self.id) {
            findings.push(
                Diagnostic::error(codes::INVALID_ID, directory, reason)
                    .with_field("id")
                    .with_package(&self.id),
            );
        }

        if let Err(reason) = validate_name(&self.name) {
            findings
                .push(Diagnostic::error(codes::INVALID_NAME, directory, reason).with_field("name"));
        }

        if let Some(version) = &self.version
            && let Err(reason) = validate_printable("version", version, MAX_VERSION_LEN, false)
        {
            findings.push(
                Diagnostic::error(codes::INVALID_VERSION, directory, reason).with_field("version"),
            );
        }

        if let Some(author) = &self.author
            && let Err(reason) = validate_printable("author", author, MAX_AUTHOR_LEN, true)
        {
            findings.push(
                Diagnostic::error(codes::INVALID_AUTHOR, directory, reason).with_field("author"),
            );
        }

        for (kind, name) in self.resources.declared() {
            match validate_resource_reference(name, kind.extension()) {
                Ok(()) => {}
                Err(reason) => findings.push(
                    Diagnostic::error(codes::INVALID_RESOURCE_REFERENCE, directory, reason)
                        .with_field(kind.key())
                        .with_resource(name),
                ),
            }
        }

        let (declared_sky, missing_sky) = self.resources.sky_group();
        if !declared_sky.is_empty() && !missing_sky.is_empty() {
            let declared = declared_sky
                .iter()
                .map(|kind| kind.key())
                .collect::<Vec<_>>()
                .join("', '");
            let missing = missing_sky
                .iter()
                .map(|kind| kind.key())
                .collect::<Vec<_>>()
                .join("', '");
            findings.push(
                Diagnostic::error(
                    codes::INCOMPLETE_SKY_GROUP,
                    directory,
                    format!(
                        "the sky resources are all-or-none: '{declared}' declared, missing '{missing}'; \
                         drop the declared one to use the engine's default sky"
                    ),
                )
                .with_field(missing_sky[0].key()),
            );
        }

        findings
    }
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("package id is empty".into());
    }
    if id.len() > MAX_ID_LEN {
        return Err(format!(
            "package id '{id}' is {} characters, the limit is {MAX_ID_LEN}",
            id.len()
        ));
    }
    if let Some(bad) = id
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '-'))
    {
        return Err(format!(
            "package id '{id}' contains '{bad}', only ASCII letters, digits, '_' and '-' are allowed"
        ));
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("display name is empty".into());
    }
    if name.len() > MAX_NAME_LEN {
        return Err(format!(
            "display name '{name}' is {} characters, the limit is {MAX_NAME_LEN}",
            name.len()
        ));
    }
    if name != name.trim() {
        return Err(format!(
            "display name '{name}' starts or ends with whitespace"
        ));
    }
    if let Some(bad) = name.chars().find(|c| !c.is_ascii_graphic() && *c != ' ') {
        return Err(format!(
            "display name '{name}' contains a character the catalog cannot store: {bad:?}"
        ));
    }
    Ok(())
}

fn validate_printable(
    field: &str,
    value: &str,
    limit: usize,
    allow_empty: bool,
) -> Result<(), String> {
    if !allow_empty && value.is_empty() {
        return Err(format!("{field} is empty"));
    }
    if value.len() > limit {
        return Err(format!(
            "{field} is {} characters, the limit is {limit}",
            value.len()
        ));
    }
    if let Some(bad) = value.chars().find(|c| !c.is_ascii_graphic() && *c != ' ') {
        return Err(format!(
            "{field} contains an unprintable character: {bad:?}"
        ));
    }
    Ok(())
}

/// A packaged file name must be one plain path segment with the role's
/// extension. Anything else could escape the package or be unreachable for the
/// engine.
fn validate_resource_reference(name: &str, expected_extension: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("resource reference is empty".into());
    }
    if name.len() > MAX_RESOURCE_NAME_LEN {
        return Err(format!(
            "resource reference '{name}' is {} characters, the limit is {MAX_RESOURCE_NAME_LEN}",
            name.len()
        ));
    }
    if name == "." || name == ".." {
        return Err(format!("resource reference '{name}' is not a file name"));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
    {
        return Err(format!(
            "resource reference '{name}' must be a single file name, found {bad:?}"
        ));
    }
    if name.starts_with(char::is_whitespace) || name.ends_with(char::is_whitespace) {
        return Err(format!(
            "resource reference '{name}' has surrounding whitespace"
        ));
    }
    if name.ends_with('.') {
        return Err(format!("resource reference '{name}' ends with a dot"));
    }
    if is_reserved_device_name(name) {
        return Err(format!(
            "resource reference '{name}' uses a reserved Windows device name"
        ));
    }
    let actual = name.rsplit_once('.').map(|(_, extension)| extension);
    if !actual.is_some_and(|extension| extension.eq_ignore_ascii_case(expected_extension)) {
        return Err(format!(
            "resource reference '{name}' must have the '.{expected_extension}' extension"
        ));
    }
    Ok(())
}

fn is_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].bytes().all(|b| b.is_ascii_digit()))
}

/// `true` when a package file belongs to the package's own resource namespace.
///
/// Derived names (for example `<id>_audio.scn` or an extra `<id>_laps.scn`) are
/// served without being listed in the manifest, matching how the installation
/// stores stock resources. The racing lines are also accepted without a
/// separator, because the engine derives them as `<id><0|1>.lsp`; only the two
/// direction digits are accepted.
#[must_use]
pub fn is_package_resource_name(id: &str, file_name: &str) -> bool {
    let id = id.to_ascii_lowercase();
    let file_name = file_name.to_ascii_lowercase();
    let Some(rest) = file_name.strip_prefix(&id) else {
        return false;
    };
    if rest.starts_with('.') || rest.starts_with('_') {
        return true;
    }
    rest.strip_suffix(".lsp")
        .is_some_and(|direction| matches!(direction, "0" | "1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str, name: &str) -> Manifest {
        Manifest {
            schema: SCHEMA_VERSION,
            id: id.into(),
            name: name.into(),
            track_type: TrackType::Sprint,
            accelerate_rendering: true,
            version: Some("1.0.0".into()),
            author: Some("author".into()),
            resources: Resources {
                geometry: format!("{id}.crp"),
                textures: format!("{id}.fsh"),
                edges: format!("{id}.edg"),
                environment: format!("{id}.env"),
                map: format!("{id}.map"),
                cameras: None,
                start_forward: format!("{id}_fstart.scn"),
                start_backward: format!("{id}_bstart.scn"),
                racing_line_forward: format!("{id}0.lsp"),
                racing_line_backward: format!("{id}1.lsp"),
                sky_textures: None,
                sky_geometry: None,
                sky_config: None,
            },
        }
    }

    #[test]
    fn accepts_a_well_formed_manifest() {
        let findings = manifest("brands_hatch_indy", "Brands Hatch Indy").validate("pkg");
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn rejects_a_foreign_schema_version() {
        let mut value = manifest("track", "Track");
        value.schema = 2;
        let findings = value.validate("pkg");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, codes::UNSUPPORTED_SCHEMA);
    }

    #[test]
    fn rejects_over_long_identity_and_name() {
        let value = manifest("abcdefghijklmnopqrst", "abcdefghijklmnopqrst");
        let findings = value.validate("pkg");
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().any(|f| f.code == codes::INVALID_ID));
        assert!(findings.iter().any(|f| f.code == codes::INVALID_NAME));
    }

    #[test]
    fn rejects_path_components_in_a_reference() {
        let mut value = manifest("track", "Track");
        value.resources.geometry = "../track.crp".into();
        let findings = value.validate("pkg");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, codes::INVALID_RESOURCE_REFERENCE);
        assert_eq!(findings[0].field.as_deref(), Some("geometry"));
    }

    #[test]
    fn rejects_a_reference_with_a_foreign_extension() {
        let mut value = manifest("track", "Track");
        value.resources.textures = "track.fsh.bak".into();
        let findings = value.validate("pkg");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, codes::INVALID_RESOURCE_REFERENCE);
    }

    #[test]
    fn rejects_a_racing_line_with_a_foreign_extension() {
        let mut value = manifest("track", "Track");
        value.resources.racing_line_forward = "track0.scn".into();
        let findings = value.validate("pkg");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, codes::INVALID_RESOURCE_REFERENCE);
        assert_eq!(findings[0].field.as_deref(), Some("racing_line_forward"));
    }

    #[test]
    fn the_racing_lines_are_required_lsp_resources() {
        for kind in [
            ResourceKind::RacingLineForward,
            ResourceKind::RacingLineBackward,
        ] {
            assert_eq!(kind.extension(), "lsp");
            assert!(kind.is_required());
        }
        assert_eq!(ResourceKind::RacingLineForward.key(), "racing_line_forward");
        assert_eq!(
            ResourceKind::RacingLineBackward.key(),
            "racing_line_backward"
        );
        assert!(!ResourceKind::Cameras.is_required());
    }

    #[test]
    fn the_sky_resources_are_optional_and_typed() {
        for (kind, key, extension) in [
            (ResourceKind::SkyTextures, "sky_textures", "fsh"),
            (ResourceKind::SkyGeometry, "sky_geometry", "bin"),
            (ResourceKind::SkyConfig, "sky_config", "txt"),
        ] {
            assert_eq!(kind.key(), key);
            assert_eq!(kind.extension(), extension);
            assert!(!kind.is_required(), "{key} is optional");
        }
        assert_eq!(ResourceKind::SKY_GROUP.len(), 3);
        assert_eq!(
            ResourceKind::SKY_GROUP
                .iter()
                .map(|kind| kind.key())
                .collect::<Vec<_>>(),
            vec!["sky_textures", "sky_geometry", "sky_config"]
        );
    }

    #[test]
    fn accepts_a_package_without_the_sky_group() {
        let findings = manifest("track", "Track").validate("pkg");
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn accepts_a_complete_sky_group() {
        let mut value = manifest("track", "Track");
        value.resources.sky_textures = Some("track_sky.fsh".into());
        value.resources.sky_geometry = Some("track_sky.bin".into());
        value.resources.sky_config = Some("track_sky.txt".into());
        let findings = value.validate("pkg");
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn rejects_a_partial_sky_group_and_names_the_missing_field() {
        let mut value = manifest("track", "Track");
        value.resources.sky_textures = Some("track_sky.fsh".into());
        value.resources.sky_geometry = Some("track_sky.bin".into());
        let findings = value.validate("pkg");
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].code, codes::INCOMPLETE_SKY_GROUP);
        assert_eq!(findings[0].field.as_deref(), Some("sky_config"));
        assert!(findings[0].message.contains("sky_config"), "{findings:?}");
    }

    #[test]
    fn rejects_a_sky_group_with_a_foreign_extension() {
        let mut value = manifest("track", "Track");
        value.resources.sky_textures = Some("track_sky.fsh".into());
        value.resources.sky_geometry = Some("track_sky.fsh".into());
        value.resources.sky_config = Some("track_sky.txt".into());
        let findings = value.validate("pkg");
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].code, codes::INVALID_RESOURCE_REFERENCE);
        assert_eq!(findings[0].field.as_deref(), Some("sky_geometry"));
    }

    #[test]
    fn accepts_a_manifest_with_a_byte_order_mark() {
        let json = "\u{feff}{\"schema\":1,\"id\":\"track\",\"name\":\"Track\",\"resources\":{\"geometry\":\"track.crp\",\"textures\":\"track.fsh\",\"edges\":\"track.edg\",\"environment\":\"track.env\",\"map\":\"track.map\",\"start_forward\":\"track_fstart.scn\",\"start_backward\":\"track_bstart.scn\",\"racing_line_forward\":\"track0.lsp\",\"racing_line_backward\":\"track1.lsp\"}}";
        let parsed = Manifest::parse("pkg", json).expect("BOM must be tolerated");
        assert_eq!(parsed.id, "track");
        assert_eq!(parsed.track_type, TrackType::Sprint);
    }

    #[test]
    fn reads_explicit_types_and_rejects_invalid_values() {
        let json = include_str!("../../../examples/CustomTracks/brands_hatch_indy/manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(json.trim_start_matches('\u{feff}')).unwrap();
        for (text, expected) in [
            ("circuit", TrackType::Circuit),
            ("sprint", TrackType::Sprint),
        ] {
            manifest["track_type"] = text.into();
            let parsed = Manifest::parse("pkg", &manifest.to_string()).unwrap();
            assert_eq!(parsed.track_type, expected);
        }
        for value in [
            serde_json::json!("oval"),
            serde_json::json!(1),
            serde_json::Value::Null,
        ] {
            manifest["track_type"] = value;
            let error = Manifest::parse("pkg", &manifest.to_string()).unwrap_err();
            assert_eq!(error.code, codes::MANIFEST_INVALID_JSON);
            assert!(error.message.contains("track_type"), "{error:?}");
        }
    }

    #[test]
    fn acceleration_preference_defaults_on_and_requires_a_boolean() {
        let json = include_str!("../../../examples/CustomTracks/brands_hatch_indy/manifest.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(json.trim_start_matches('\u{feff}')).unwrap();
        assert!(
            Manifest::parse("pkg", &manifest.to_string())
                .unwrap()
                .accelerate_rendering
        );
        for enabled in [true, false] {
            manifest["accelerate_rendering"] = enabled.into();
            let parsed = Manifest::parse("pkg", &manifest.to_string()).unwrap();
            assert_eq!(parsed.accelerate_rendering, enabled);
        }
        for invalid in [
            serde_json::json!("false"),
            serde_json::json!(0),
            serde_json::Value::Null,
        ] {
            manifest["accelerate_rendering"] = invalid;
            let error = Manifest::parse("pkg", &manifest.to_string()).unwrap_err();
            assert_eq!(error.code, codes::MANIFEST_INVALID_JSON);
            assert!(error.message.contains("accelerate_rendering"));
        }
    }

    #[test]
    fn rejects_unknown_manifest_fields() {
        let error = Manifest::parse(
            "pkg",
            r#"{"schema":1,"id":"x","name":"X","resources":{},"extra":1}"#,
        )
        .expect_err("unknown field must not be ignored");
        assert_eq!(error.code, codes::MANIFEST_INVALID_JSON);
    }

    #[test]
    fn derived_names_follow_the_package_stem() {
        assert!(is_package_resource_name("coastal", "Coastal_audio.scn"));
        assert!(is_package_resource_name("coastal", "coastal.env"));
        assert!(!is_package_resource_name("coastal", "coastal2.env"));
        assert!(!is_package_resource_name("coastal", "manifest.json"));
    }

    #[test]
    fn racing_lines_are_accepted_for_the_two_directions_only() {
        assert!(is_package_resource_name("demo_track", "demo_track0.lsp"));
        assert!(is_package_resource_name("demo_track", "DEMO_TRACK1.LSP"));
        assert!(!is_package_resource_name("demo_track", "demo_track2.lsp"));
        assert!(!is_package_resource_name("demo_track", "demo_track9.lsp"));
        assert!(!is_package_resource_name(
            "demo_track",
            "demo_track0.lsp.bak"
        ));
        assert!(!is_package_resource_name("demo_track", "demo_track00.lsp"));
        assert!(!is_package_resource_name("demo_track", "coastal0.lsp"));
    }
}
