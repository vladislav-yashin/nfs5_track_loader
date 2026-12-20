//! 32-bit ASI entry point for the custom-track loader.
//!
//! Ultimate ASI Loader resolves `InitializeASI` in every `*.asi` file it finds.
//! All work happens there and never in `DllMain`, so no loader lock is held while
//! the configuration and packages are read.
//!
//! Current scope: executable guard, configuration, package discovery, startup log,
//! the file layer that serves package resources, catalogue injection and the
//! front-end display names of the injected circuits.

#[cfg(any(target_arch = "x86", test))]
mod arena;
mod config;
#[cfg(target_arch = "x86")]
mod find;
#[cfg(target_arch = "x86")]
mod hooks;
#[cfg(target_arch = "x86")]
mod iat;
mod identity;
#[cfg(target_arch = "x86")]
mod inject;
#[cfg(target_arch = "x86")]
mod location_setup;
mod log;
#[cfg(any(target_arch = "x86", test))]
mod package_renderer;
#[cfg(target_arch = "x86")]
mod patch;
#[cfg(any(target_arch = "x86", test))]
mod pe;
#[cfg_attr(not(target_arch = "x86"), allow(dead_code))]
mod render;
#[cfg(target_arch = "x86")]
mod strings;
#[cfg(target_arch = "x86")]
mod track_fsh;
#[cfg_attr(not(target_arch = "x86"), allow(dead_code))]
mod trampoline;
#[cfg_attr(not(target_arch = "x86"), allow(dead_code))]
mod vfs;

use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::sync::Once;

use nfs5_custom_tracks_core::{
    CUSTOM_TRACKS_DIR, DiscoveryOptions, FIRST_PACKAGE_TITLE, Package, StockCatalogue,
    StockCatalogue as Catalogue, discover, encode_record_with_type, locate_catalogue,
    next_free_number, next_free_title, plan_labels,
};

static INIT: Once = Once::new();

/// Environment override used by the passive smoke test; ignored in normal use.
const ROOT_OVERRIDE: &str = "NFS5_CUSTOM_TRACKS_ROOT";

unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
}

#[unsafe(no_mangle)]
pub extern "C" fn InitializeASI() {
    INIT.call_once(|| {
        // Never unwind into the game or the ASI loader.
        let _ = std::panic::catch_unwind(run);
    });
}

fn run() {
    let override_root = std::env::var(ROOT_OVERRIDE)
        .ok()
        .filter(|value| !value.is_empty());
    let Some(root) = override_root
        .as_deref()
        .map(PathBuf::from)
        .or_else(game_root)
    else {
        return;
    };

    let config = config::Config::load(&root);
    log::install_global(log::Logger::new(&root, config.log_level));

    log::info(format!(
        "nfs5-custom-tracks {} starting, log '{}'",
        env!("CARGO_PKG_VERSION"),
        root.join(log::FILE_NAME).display()
    ));
    log::trace(format!(
        "game root '{}', enabled={}, log level {}",
        root.display(),
        config.enabled,
        config.log_level
    ));

    if override_root.is_none() && !verify_executable() {
        return;
    }
    // The executable guard gates every patch, including the renderer dispatch
    // table: a process that was not verified gets the file layer and nothing else.
    let executable_verified = override_root.is_none();

    if !config.enabled {
        log::info("loader disabled by configuration");
        return;
    }

    #[cfg(target_arch = "x86")]
    if executable_verified && config.expanded_track_arena {
        let module = unsafe { GetModuleHandleW(core::ptr::null()) };
        match arena::expand(module as usize) {
            Ok(()) => log::info("native track arena: 48 MiB requested before allocation"),
            Err(reason) => log::warn(format!("native track arena unchanged: {reason}")),
        }
    }

    let stock = load_catalogue(&root);
    let custom_tracks = root.join(CUSTOM_TRACKS_DIR);
    if !custom_tracks.is_dir() {
        log::info(format!(
            "no packages: '{}' does not exist",
            custom_tracks.display()
        ));
        return;
    }

    let discovery = discover(
        &custom_tracks,
        &DiscoveryOptions {
            stock: stock.as_ref(),
        },
    );

    for package in &discovery.packages {
        log::info(format!(
            "package ok: {} \"{}\" ({} file(s), '{}')",
            package.id(),
            package.name(),
            package.file_count(),
            package.root().display()
        ));
        for warning in package.warnings() {
            log::warn(format!(
                "package {}: {}: {}",
                package.id(),
                warning.code,
                warning.message
            ));
        }
    }

    for rejected in &discovery.rejected {
        log::error(format!(
            "package rejected: {} ('{}')",
            rejected.package.as_deref().unwrap_or("unknown"),
            rejected.directory
        ));
        for diagnostic in &rejected.diagnostics {
            log::error(format!("  {}: {}", diagnostic.code, diagnostic.message));
        }
    }

    log::info(format!(
        "discovery complete: {} installed, {} rejected, {} warning(s)",
        discovery.packages.len(),
        discovery.rejected.len(),
        discovery.warnings().count()
    ));

    let injection = build_records(stock.as_ref(), &discovery.packages);
    let files = vfs::VirtualFiles::new(&root, discovery.packages);
    let served = files.len();
    log::trace("resolving the game module");
    let module = unsafe { GetModuleHandleW(core::ptr::null()) };
    log::trace(format!("game module at {module:p}"));
    if module.is_null() {
        log::error("cannot resolve the game module; file layer not installed");
        return;
    }
    install_game_layer(
        module,
        files,
        injection,
        served,
        &config,
        executable_verified,
    );
}

#[cfg(target_arch = "x86")]
fn install_game_layer(
    module: *mut core::ffi::c_void,
    files: vfs::VirtualFiles,
    injection: Injection,
    served: usize,
    config: &config::Config,
    executable_verified: bool,
) {
    let installed = unsafe { hooks::install(module, files) };
    log::info(format!(
        "file layer installed for {served} package(s): CreateFileA={}, track-scan={}",
        installed.create_file, installed.find
    ));
    if !installed.create_file {
        log::error("package resources cannot be served without the CreateFileA hook");
    }

    if config.accelerate_rendering {
        package_renderer::install(config, executable_verified, installed.create_file);
    } else {
        install_diagnostics(module, config, executable_verified);
    }
    if !executable_verified {
        return;
    }
    if !config.inject_catalogue {
        log::info("catalogue injection disabled by configuration");
        return;
    }
    if !injection.records.is_empty() {
        match unsafe { location_setup::install(module) } {
            Ok(()) => log::info("Location Setup missing-preview guard installed"),
            Err(error) => log::error(format!(
                "Location Setup preview fallback is unavailable: {error}"
            )),
        }
    }
    match unsafe { inject::install(module, injection.records) } {
        Ok(()) => {}
        Err(error) => log::error(format!("catalogue injection is unavailable: {error}")),
    }

    let named = unsafe { strings::install(module, injection.labels) };
    log::info(format!(
        "front-end names registered: circuit list={}, selector={}",
        named.global, named.pack
    ));
}

#[cfg(target_arch = "x86")]
fn install_diagnostics(
    module: *mut core::ffi::c_void,
    config: &config::Config,
    executable_verified: bool,
) {
    let acceleration = render::Acceleration {
        enabled: false,
        plugin: config.renderer_plugin.clone(),
        page: config.acceleration_page,
        trace: config.material_trace,
        executable_verified,
    };
    if executable_verified && config.native_projection_simd {
        unsafe { render::projection_batch::install() };
    }
    // Keep diagnostics and alternate rasterization mutually exclusive.
    if executable_verified
        && (config.native_append_shadow || config.native_append_fast || config.native_append_ab)
        && !config.material_trace
    {
        unsafe {
            render::append_shadow::install(
                (config.native_append_fast || config.native_append_ab)
                    && !config.native_append_shadow,
                config.native_append_ab && !config.native_append_shadow,
            )
        };
    } else if executable_verified && config.native_mesh_profile && !config.material_trace {
        unsafe { render::mesh_profile::install() };
    } else if executable_verified && config.pre_gather_trace {
        unsafe { render::mapped_track::install(module) };
        unsafe { render::pass_trace::install() };
        unsafe { render::transform_trace::install() };
        render::stock_preview::configure(
            config.stock_vertex_preview,
            config.stock_vertex_before_append,
        );
        unsafe { render::target_trace::install() };
        unsafe { render::pre_gather::install() };
    }
    if render::install(module, &acceleration) {
        log::info(
            "accelerated rendering path installed; the dispatch table is rewritten when it verifies",
        );
    }
}

#[cfg(not(target_arch = "x86"))]
fn install_game_layer(
    _module: *mut core::ffi::c_void,
    _files: vfs::VirtualFiles,
    _injection: Injection,
    served: usize,
    config: &config::Config,
    executable_verified: bool,
) {
    let _ = served;
    let acceleration = render::Acceleration {
        enabled: config.accelerate_rendering,
        plugin: config.renderer_plugin.clone(),
        page: config.acceleration_page,
        trace: config.material_trace,
        executable_verified,
    };
    render::install(core::ptr::null_mut(), &acceleration);
    log::warn("this build has no hook layer: build the ASI for i686-pc-windows-gnu");
}

/// One package's display name and the front-end label ids reserved for it.
#[cfg_attr(not(target_arch = "x86"), allow(dead_code))]
struct LabelRegistration {
    title: u16,
    selector: u16,
    name: CString,
}

/// Catalogue records and display names prepared for the installed packages.
#[derive(Default)]
struct Injection {
    records: Vec<Vec<u8>>,
    labels: Vec<LabelRegistration>,
}

/// Builds one catalogue record per package with identities that are free in the
/// installation, together with the label ids that name them.
fn build_records(stock: Option<&StockCatalogue>, packages: &[Package]) -> Injection {
    if packages.is_empty() {
        return Injection::default();
    }
    let (mut number, first_title) = match stock {
        Some(catalogue) => (
            next_free_number(catalogue),
            next_free_title(catalogue).max(FIRST_PACKAGE_TITLE),
        ),
        None => (1, FIRST_PACKAGE_TITLE),
    };

    // A circuit is named through its title id and through the selector id
    // `title + 0x28`, so both ids belong to the package and the titles of two
    // packages are never adjacent: one package's title must not become another
    // package's selector.
    let plan = plan_labels(first_title, packages.len());
    log::info(format!(
        "front-end label ids from {first_title}: {} of {} package(s) assigned",
        plan.len(),
        packages.len()
    ));

    let mut injection = Injection::default();
    for (package, labels) in packages.iter().zip(&plan) {
        let track_type = package.manifest().track_type;
        injection.records.push(encode_record_with_type(
            number,
            labels.title,
            package.id(),
            package.name(),
            track_type,
        ));
        log::info(format!(
            "record plan: {} -> id {number}, title {}, selector {}, track type {track_type:?}",
            package.id(),
            labels.title,
            labels.selector
        ));
        match CString::new(package.name()) {
            Ok(name) => injection.labels.push(LabelRegistration {
                title: labels.title,
                selector: labels.selector,
                name,
            }),
            Err(_) => log::error(format!(
                "package {}: the display name cannot be stored as a C string",
                package.id()
            )),
        }
        number = number.saturating_add(1);
    }

    // A circuit with no label ids would be listed under the engine's fallback
    // text, so it is reported instead of being registered without a name.
    for package in &packages[plan.len()..] {
        log::error(format!(
            "package {}: no free front-end string id left; the circuit is not registered",
            package.id()
        ));
    }
    injection
}

fn game_root() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    executable.parent().map(Path::to_path_buf)
}

fn verify_executable() -> bool {
    let Some(executable) = std::env::current_exe().ok() else {
        log::error("cannot resolve the running executable");
        return false;
    };
    match identity::read_file(&executable) {
        Ok(identity) if identity.is_supported() => {
            log::info(format!(
                "executable verified: timestamp {:#010X}, image size {:#010X}",
                identity.timestamp, identity.image_size
            ));
            true
        }
        Ok(identity) => {
            log::error(format!(
                "unsupported executable (timestamp {:#010X}, image size {:#010X}); \
                 expected {:#010X} and {:#010X}, loader disabled",
                identity.timestamp,
                identity.image_size,
                identity::EXPECTED_TIMESTAMP,
                identity::EXPECTED_IMAGE_SIZE
            ));
            false
        }
        Err(error) => {
            log::error(format!("executable check failed: {error}; loader disabled"));
            false
        }
    }
}

fn load_catalogue(root: &Path) -> Option<Catalogue> {
    let path = locate_catalogue(root)?;
    match StockCatalogue::load(&path) {
        Ok(catalogue) => {
            log::info(format!(
                "catalogue: '{}' ({} circuits)",
                path.display(),
                catalogue.len()
            ));
            Some(catalogue)
        }
        Err(diagnostic) => {
            log::warn(format!(
                "catalogue '{}' is unusable ({}: {}); \
                 identity checks are limited to installed packages",
                path.display(),
                diagnostic.code,
                diagnostic.message
            ));
            None
        }
    }
}
