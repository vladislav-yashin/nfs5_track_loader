use std::fs;

use nfs5_custom_tracks_core::{MANIFEST_FILE, codes, load_package};

mod support;
use support::Workspace;

#[test]
fn loads_a_complete_package_and_serves_derived_files() {
    let workspace = Workspace::new();
    let dir = workspace.package("custom", "test_circuit", "Test Circuit", |_| {});
    fs::write(dir.join("test_circuit_audio.scn"), b"placeholder").expect("derived resource");
    fs::write(dir.join("unrelated.bin"), b"unrelated").expect("unrelated file");

    let package = load_package(&dir).expect("package must load");
    assert_eq!(package.id(), "test_circuit");
    assert_eq!(package.file_count(), 10);
    assert!(package.resolve("TEST_CIRCUIT.CRP").is_some());
    assert!(package.resolve("test_circuit0.lsp").is_some());
    assert!(package.resolve("test_circuit1.lsp").is_some());
    assert!(package.resolve("test_circuit_audio.scn").is_some());
    assert!(package.resolve("test_circuit_cameras.scn").is_none());
    assert!(package.resolve("unrelated.bin").is_none());
    assert!(package.resolve("../test_circuit.crp").is_none());
    assert!(package.resolve("sub/test_circuit.crp").is_none());
}

#[test]
fn reports_every_missing_resource_in_one_pass() {
    let workspace = Workspace::new();
    let dir = workspace.package("incomplete", "test_circuit", "Test Circuit", |files| {
        files.retain(|file| file != "test_circuit.fsh" && file != "test_circuit.edg");
    });

    let findings = load_package(&dir).expect_err("missing resources must be rejected");
    let missing: Vec<_> = findings
        .iter()
        .filter(|finding| finding.code == codes::MISSING_RESOURCE)
        .collect();
    assert_eq!(missing.len(), 2);
    assert!(
        missing
            .iter()
            .any(|finding| finding.field.as_deref() == Some("textures"))
    );
    assert!(
        missing
            .iter()
            .any(|finding| finding.field.as_deref() == Some("edges"))
    );
}

#[test]
fn reports_a_missing_manifest() {
    let workspace = Workspace::new();
    let dir = workspace.directory("empty");
    fs::create_dir_all(&dir).expect("package dir");

    let findings = load_package(&dir).expect_err("missing manifest must be rejected");
    assert_eq!(findings[0].code, codes::MANIFEST_MISSING);
}

#[test]
fn reports_an_unreadable_manifest() {
    let workspace = Workspace::new();
    let dir = workspace.directory("unreadable");
    fs::create_dir_all(dir.join(MANIFEST_FILE)).expect("manifest directory");

    let findings = load_package(&dir).expect_err("manifest directory is not a manifest");
    assert_eq!(findings[0].code, codes::MANIFEST_UNREADABLE);
}

#[test]
fn declares_the_optional_camera_scene_resource() {
    let workspace = Workspace::new();
    let dir = workspace.package("with_cameras", "cam_track", "Camera Track", |_| {});
    let manifest = support::manifest_json("cam_track", "Camera Track").replace(
        "\"start_forward\"",
        "\"cameras\": \"cam_track_cameras.scn\",\n    \"start_forward\"",
    );
    fs::write(dir.join(MANIFEST_FILE), manifest).expect("manifest");
    fs::write(dir.join("cam_track_cameras.scn"), b"placeholder").expect("camera scene");

    let package = load_package(&dir).expect("camera scene is optional but declared");
    assert_eq!(package.file_count(), 10);
    assert!(package.resolve("cam_track_cameras.scn").is_some());
}

#[test]
fn rejects_a_package_without_the_forward_racing_line() {
    let workspace = Workspace::new();
    let dir = workspace.package("no_racing_line", "test_circuit", "Test Circuit", |files| {
        files.retain(|file| file != "test_circuit0.lsp");
    });

    let findings = load_package(&dir).expect_err("a missing racing line must be rejected");
    let missing: Vec<_> = findings
        .iter()
        .filter(|finding| finding.code == codes::MISSING_RESOURCE)
        .collect();
    assert_eq!(missing.len(), 1, "{findings:?}");
    assert_eq!(missing[0].field.as_deref(), Some("racing_line_forward"));
    assert_eq!(missing[0].resource.as_deref(), Some("test_circuit0.lsp"));
}

#[test]
fn accepts_a_package_without_sky_resources() {
    let workspace = Workspace::new();
    let dir = workspace.package("no_sky", "test_circuit", "Test Circuit", |_| {});

    let package = load_package(&dir).expect("the sky group is optional");
    assert_eq!(package.file_count(), 9);
    assert!(package.resolve("test_circuit_sky.fsh").is_none());
}

#[test]
fn serves_a_complete_sky_group() {
    let workspace = Workspace::new();
    let sky = [
        ("sky_textures", "test_circuit_sky.fsh"),
        ("sky_geometry", "test_circuit_sky.bin"),
        ("sky_config", "test_circuit_sky.txt"),
    ];
    let manifest = support::manifest_json_with_sky("test_circuit", "Test Circuit", &sky);
    let mut files = support::standard_files("test_circuit");
    for (_, file) in sky {
        files.push(file.into());
    }
    let files = files.iter().map(String::as_str).collect::<Vec<_>>();
    let dir = workspace.package_with_manifest("with_sky", &manifest, &files);

    let package = load_package(&dir).expect("a complete sky group is valid");
    assert_eq!(package.file_count(), 12);
    assert!(package.resolve("test_circuit_sky.fsh").is_some());
    assert!(package.resolve("test_circuit_sky.bin").is_some());
    assert!(package.resolve("test_circuit_sky.txt").is_some());
}

#[test]
fn rejects_a_partial_sky_group_naming_the_missing_field() {
    let workspace = Workspace::new();
    let sky = [
        ("sky_textures", "test_circuit_sky.fsh"),
        ("sky_geometry", "test_circuit_sky.bin"),
    ];
    let manifest = support::manifest_json_with_sky("test_circuit", "Test Circuit", &sky);
    let mut files = support::standard_files("test_circuit");
    for (_, file) in sky {
        files.push(file.into());
    }
    let files = files.iter().map(String::as_str).collect::<Vec<_>>();
    let dir = workspace.package_with_manifest("partial_sky", &manifest, &files);

    let findings = load_package(&dir).expect_err("a partial sky group must be rejected");
    let finding = findings
        .iter()
        .find(|finding| finding.code == codes::INCOMPLETE_SKY_GROUP)
        .unwrap_or_else(|| panic!("{findings:?}"));
    assert_eq!(finding.field.as_deref(), Some("sky_config"));
    assert!(finding.message.contains("sky_config"), "{finding:?}");
}
