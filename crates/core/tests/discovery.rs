use nfs5_custom_tracks_core::{
    DiscoveryOptions, MANIFEST_FILE, Severity, codes, discover, load_package,
};

mod support;
use support::{Workspace, manifest_json, stock_with};

#[test]
fn discovers_a_valid_package() {
    let workspace = Workspace::new();
    workspace.package("circuit", "test_circuit", "Test Circuit", |_| {});

    let discovery = workspace.discover();
    assert!(discovery.rejected.is_empty(), "{:?}", discovery.rejected);
    assert_eq!(discovery.packages.len(), 1);
    let package = &discovery.packages[0];
    assert_eq!(package.id(), "test_circuit");
    assert_eq!(package.name(), "Test Circuit");
    assert!(package.resolve("TEST_CIRCUIT.CRP").is_some());
    assert!(package.warnings().is_empty());
}

#[test]
fn rejects_an_unsupported_schema_version() {
    let workspace = Workspace::new();
    let manifest = manifest_json("future", "Future").replace("\"schema\": 1", "\"schema\": 2");
    workspace.package_with_manifest("future", &manifest, &["future.crp"]);

    let discovery = workspace.discover();
    assert!(discovery.packages.is_empty());
    assert_eq!(discovery.rejected.len(), 1);
    assert_eq!(
        discovery.rejected[0].diagnostics[0].code,
        codes::UNSUPPORTED_SCHEMA
    );
}

#[test]
fn rejects_a_package_with_a_missing_required_resource() {
    let workspace = Workspace::new();
    workspace.package("broken", "broken", "Broken", |files| {
        files.retain(|file| file != "broken.fsh");
    });

    let discovery = workspace.discover();
    assert!(discovery.packages.is_empty());
    assert_eq!(discovery.rejected.len(), 1);
    assert!(
        discovery.rejected[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == codes::MISSING_RESOURCE)
    );
}

#[test]
fn rejects_two_directories_claiming_the_same_identity() {
    let workspace = Workspace::new();
    workspace.package("first", "same_track", "Same Track", |_| {});
    workspace.package("second", "same_track", "Same Track Copy", |_| {});

    let discovery = workspace.discover();
    assert_eq!(discovery.packages.len(), 1);
    assert_eq!(discovery.rejected.len(), 1);
    assert_eq!(
        discovery.rejected[0].diagnostics[0].code,
        codes::DUPLICATE_PACKAGE_ID
    );
}

#[test]
fn rejects_an_identity_used_by_a_built_in_circuit() {
    let workspace = Workspace::new();
    workspace.package("coastal_copy", "coastal", "Coastal Copy", |_| {});
    let stock = stock_with("coastal", "Coastal");

    let discovery = discover(
        workspace.root(),
        &DiscoveryOptions {
            stock: Some(&stock),
        },
    );
    assert!(discovery.packages.is_empty());
    assert_eq!(
        discovery.rejected[0].diagnostics[0].code,
        codes::STOCK_ID_CONFLICT
    );
}

#[test]
fn warns_when_a_display_name_collides_with_a_built_in_circuit() {
    let workspace = Workspace::new();
    workspace.package("namesake", "brands_hatch", "Coastal", |_| {});
    let stock = stock_with("coastal", "Coastal");

    let discovery = discover(
        workspace.root(),
        &DiscoveryOptions {
            stock: Some(&stock),
        },
    );
    assert_eq!(discovery.packages.len(), 1);
    let warnings: Vec<_> = discovery.warnings().collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, codes::DUPLICATE_DISPLAY_NAME);
    assert_eq!(warnings[0].severity, Severity::Warning);
}

#[test]
fn rejects_a_reference_outside_the_package() {
    let workspace = Workspace::new();
    let manifest = manifest_json("escape", "Escape").replace(
        "\"geometry\": \"escape.crp\"",
        "\"geometry\": \"../escape.crp\"",
    );
    workspace.package_with_manifest("escape", &manifest, &["escape.crp"]);

    let findings = load_package(&workspace.directory("escape")).expect_err("traversal must fail");
    assert_eq!(findings[0].code, codes::INVALID_RESOURCE_REFERENCE);
    assert_eq!(findings[0].field.as_deref(), Some("geometry"));
}

#[test]
fn rejects_an_over_long_identity() {
    let workspace = Workspace::new();
    let id = "abcdefghijklmnopqrst";
    workspace.package("long_id", id, "Long Id", |_| {});

    let discovery = workspace.discover();
    assert!(discovery.packages.is_empty());
    assert!(
        discovery.rejected[0]
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == codes::INVALID_ID)
    );
}

#[test]
fn keeps_a_valid_package_when_a_sibling_is_broken() {
    let workspace = Workspace::new();
    workspace.package("valid", "valid_track", "Valid Track", |_| {});
    workspace.package("broken", "broken_track", "Broken Track", |files| {
        files.retain(|file| file != "broken_track.edg");
    });

    let discovery = workspace.discover();
    assert_eq!(discovery.packages.len(), 1);
    assert_eq!(discovery.packages[0].id(), "valid_track");
    assert_eq!(discovery.rejected.len(), 1);
    assert_eq!(
        discovery.rejected[0].directory,
        workspace.directory("broken").to_string_lossy().into_owned()
    );
}

#[test]
fn reports_a_malformed_manifest() {
    let workspace = Workspace::new();
    workspace.package_with_manifest("malformed", "{ not json", &[]);

    let discovery = workspace.discover();
    assert_eq!(discovery.rejected.len(), 1);
    assert_eq!(
        discovery.rejected[0].diagnostics[0].code,
        codes::MANIFEST_INVALID_JSON
    );
}

#[test]
fn rejects_unknown_manifest_fields() {
    let workspace = Workspace::new();
    let manifest = manifest_json("typo", "Typo").replace(
        "\"version\": \"1.0.0\",",
        "\"version\": \"1.0.0\", \"displat_name\": \"Typo\",",
    );
    workspace.package_with_manifest("typo", &manifest, &[]);

    let discovery = workspace.discover();
    assert_eq!(discovery.rejected.len(), 1);
    assert_eq!(
        discovery.rejected[0].diagnostics[0].code,
        codes::MANIFEST_INVALID_JSON
    );
}

#[test]
fn a_missing_package_root_is_empty_not_an_error() {
    let temp = support::TempDir::new("empty");
    let discovery = discover(
        &temp.path().join("CustomTracks"),
        &DiscoveryOptions::default(),
    );
    assert!(discovery.packages.is_empty());
    assert!(discovery.rejected.is_empty());
    assert!(!discovery.has_errors());
}

#[test]
fn a_package_without_a_manifest_is_reported() {
    let workspace = Workspace::new();
    let dir = workspace.directory("empty");
    std::fs::create_dir_all(&dir).expect("package dir");

    let discovery = workspace.discover();
    assert_eq!(discovery.rejected.len(), 1);
    assert_eq!(
        discovery.rejected[0].diagnostics[0].code,
        codes::MANIFEST_MISSING
    );
    assert_eq!(
        discovery.rejected[0].diagnostics[0].directory,
        dir.to_string_lossy().into_owned()
    );
}

#[test]
fn manifest_file_name_is_stable() {
    assert_eq!(MANIFEST_FILE, "manifest.json");
}
