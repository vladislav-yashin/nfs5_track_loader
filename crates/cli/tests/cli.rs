use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn examples_custom_tracks() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("CustomTracks")
}

fn run(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nfs5tracks"))
        .args(arguments)
        .output()
        .expect("run nfs5tracks")
}

#[test]
fn reports_the_example_package_as_valid() {
    let root = examples_custom_tracks();
    let output = run(&["check", root.to_str().expect("utf-8 path")]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("brands_hatch_indy"), "{stdout}");
    assert!(stdout.contains("1 installed"), "{stdout}");
}

#[test]
fn list_prints_one_circuit_per_line() {
    let root = examples_custom_tracks();
    let output = run(&["list", root.to_str().expect("utf-8 path")]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    let lines: Vec<_> = stdout.lines().collect();
    assert_eq!(lines, vec!["brands_hatch_indy\tBrands Hatch Indy"]);
}

#[test]
fn json_output_is_parseable() {
    let root = examples_custom_tracks();
    let output = run(&["check", root.to_str().expect("utf-8 path"), "--json"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("json report");
    assert_eq!(value["summary"]["installed"], 1);
    assert_eq!(value["packages"][0]["id"], "brands_hatch_indy");
    assert_eq!(value["packages"][0]["files"], 12);
}

#[test]
fn exits_with_one_when_a_package_is_rejected() {
    let temp = std::env::temp_dir().join(format!("nfs5-cli-{}", std::process::id()));
    let package = temp.join("CustomTracks").join("broken");
    let _ = fs::remove_dir_all(&temp);
    fs::create_dir_all(&package).expect("package dir");
    fs::write(package.join("manifest.json"), r#"{"schema": 2, "id": "broken", "name": "Broken", "resources": {"geometry": "broken.crp", "textures": "broken.fsh", "edges": "broken.edg", "environment": "broken.env", "map": "broken.map", "start_forward": "broken_fstart.scn", "start_backward": "broken_bstart.scn", "racing_line_forward": "broken0.lsp", "racing_line_backward": "broken1.lsp"}}"#).expect("manifest");

    let root = temp.join("CustomTracks");
    let output = run(&["check", root.to_str().expect("utf-8 path")]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("unsupported_schema"), "{stdout}");

    let _ = fs::remove_dir_all(&temp);
}
