//! Command line entry point for the custom-track package checks.
//!
//! The same discovery code runs inside the ASI; this binary exists so authors
//! and agents can validate packages without launching the game.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use nfs5_custom_tracks_core::{
    Discovery, DiscoveryOptions, Package, StockCatalogue, discover, locate_catalogue,
};

const USAGE: &str = "\
nfs5tracks - check custom Need for Speed: Porsche Unleashed circuits

Usage:
  nfs5tracks check <CustomTracks dir> [--game <install dir>] [--json]
  nfs5tracks list  <CustomTracks dir> [--game <install dir>] [--json]

Options:
  --game <dir>  Compare package identities with the installation's catalog.
  --json        Print machine-readable output.
  -h, --help    Show this help.

Exit codes: 0 success, 1 rejected package, 2 usage or catalogue problem.
";

#[derive(Clone, Copy)]
enum Command {
    Check,
    List,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let mut arguments = std::env::args().skip(1);
    let Some(first) = arguments.next() else {
        print!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    };

    if matches!(first.as_str(), "-h" | "--help" | "help") {
        print!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    if matches!(first.as_str(), "-V" | "--version") {
        println!("nfs5tracks {}", env!("CARGO_PKG_VERSION"));
        return Ok(ExitCode::SUCCESS);
    }

    let command = match first.as_str() {
        "check" => Command::Check,
        "list" => Command::List,
        other => return Err(format!("unknown command '{other}'\n\n{USAGE}")),
    };

    let mut custom_tracks = None;
    let mut game = None;
    let mut json = false;

    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--json" => json = true,
            "--game" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--game needs an installation directory".to_owned())?;
                game = Some(PathBuf::from(value));
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option '{other}'\n\n{USAGE}"));
            }
            other => {
                if custom_tracks.is_some() {
                    return Err(format!("unexpected argument '{other}'\n\n{USAGE}"));
                }
                custom_tracks = Some(PathBuf::from(other));
            }
        }
    }

    let custom_tracks =
        custom_tracks.ok_or_else(|| format!("the package directory is missing\n\n{USAGE}"))?;

    let stock = match game {
        Some(root) => {
            let path = locate_catalogue(&root).ok_or_else(|| {
                format!(
                    "no catalog found under '{}': expected FEData/Data/nfs5.trk",
                    root.display()
                )
            })?;
            let catalogue = StockCatalogue::load(&path).map_err(|error| error.message)?;
            Some((path, catalogue))
        }
        None => None,
    };

    let discovery = discover(
        &custom_tracks,
        &DiscoveryOptions {
            stock: stock.as_ref().map(|(_, catalogue)| catalogue),
        },
    );

    match (command, json) {
        (Command::Check, false) => print_check(&custom_tracks, stock.as_ref(), &discovery),
        (Command::List, false) => print_list(&discovery),
        (Command::Check, true) => print_json(&custom_tracks, stock.as_ref(), &discovery),
        (Command::List, true) => print_list_json(&discovery),
    }

    let code = if discovery.has_errors() { 1 } else { 0 };
    Ok(ExitCode::from(code))
}

fn print_check(
    custom_tracks: &Path,
    stock: Option<&(PathBuf, StockCatalogue)>,
    discovery: &Discovery,
) {
    println!("custom tracks: {}", custom_tracks.display());
    match stock {
        Some((path, catalogue)) => println!(
            "built-in catalog: {} ({} circuits)",
            path.display(),
            catalogue.len()
        ),
        None => println!("built-in catalog: not checked (pass --game to compare identities)"),
    }
    println!();

    if discovery.packages.is_empty() && discovery.rejected.is_empty() {
        println!("no packages installed");
        return;
    }

    for package in &discovery.packages {
        println!(
            "  ok    {:<20} \"{}\"  {} file(s)",
            package.id(),
            package.name(),
            package.file_count()
        );
        for warning in package.warnings() {
            println!("        warning: {}", describe(warning));
        }
    }

    for rejected in &discovery.rejected {
        println!(
            "  error {:<20} {}",
            rejected.package.as_deref().unwrap_or("-"),
            rejected.directory
        );
        for diagnostic in &rejected.diagnostics {
            println!("        {}", describe(diagnostic));
        }
    }

    println!();
    println!(
        "summary: {} installed, {} warning(s), {} rejected",
        discovery.packages.len(),
        discovery.warnings().count(),
        discovery.rejected.len()
    );
}

fn print_list(discovery: &Discovery) {
    for package in &discovery.packages {
        println!("{}\t{}", package.id(), package.name());
    }
}

fn describe(diagnostic: &nfs5_custom_tracks_core::Diagnostic) -> String {
    let mut text = format!("{}: {}", diagnostic.code, diagnostic.message);
    if let Some(field) = &diagnostic.field {
        text.push_str(&format!(" [field: {field}]"));
    }
    text
}

fn print_json(
    custom_tracks: &Path,
    stock: Option<&(PathBuf, StockCatalogue)>,
    discovery: &Discovery,
) {
    let value = serde_json::json!({
        "custom_tracks": custom_tracks.display().to_string(),
        "catalogue": stock.as_ref().map(|(path, catalogue)| serde_json::json!({
            "path": path.display().to_string(),
            "circuits": catalogue.len(),
        })),
        "packages": discovery.packages.iter().map(package_json).collect::<Vec<_>>(),
        "rejected": discovery.rejected.iter().map(|rejected| serde_json::json!({
            "directory": rejected.directory,
            "package": rejected.package,
            "diagnostics": rejected.diagnostics,
        })).collect::<Vec<_>>(),
        "summary": {
            "installed": discovery.packages.len(),
            "warnings": discovery.warnings().count(),
            "rejected": discovery.rejected.len(),
        },
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&value).expect("serializable report")
    );
}

fn print_list_json(discovery: &Discovery) {
    let value = serde_json::json!({
        "packages": discovery.packages.iter().map(|package| serde_json::json!({
            "id": package.id(),
            "name": package.name(),
        })).collect::<Vec<_>>(),
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&value).expect("serializable report")
    );
}

fn package_json(package: &Package) -> serde_json::Value {
    serde_json::json!({
        "id": package.id(),
        "name": package.name(),
        "directory": package.root().display().to_string(),
        "files": package.file_count(),
        "warnings": package.warnings(),
    })
}

#[cfg(test)]
mod tests {
    use nfs5_custom_tracks_core::codes;

    #[test]
    fn stable_codes_are_documented() {
        assert_eq!(codes::MISSING_RESOURCE, "missing_resource");
        assert_eq!(codes::DUPLICATE_PACKAGE_ID, "duplicate_package_id");
    }
}
