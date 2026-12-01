//! Watching the renderer plug-in load, and taking over its dispatch table.
//!
//! `THRASH_opendll` (`0x00574FA0`) loads the plug-in with `LoadLibraryA` and then
//! resolves one `_THRASH_*@n` export per name with `GetProcAddress`, storing each
//! result in the table at `0x006BD910..=0x006BD9B8`. Both functions are imported
//! by the executable, so both thunks are observed:
//!
//! 1. the plug-in's module handle is captured when it is loaded, which also lets
//!    the device capture hook the plug-in's own imports;
//! 2. every resolved export address is recorded against its slot;
//! 3. once every name the engine asks for has been resolved, the table is
//!    compared against those addresses ([`slots::verify`]) and only then are the
//!    entries this build draws through replaced.
//!
//! If the comparison does not reproduce the plug-in's exports, nothing is
//! overwritten and acceleration is refused. The loader's file layer, catalogue
//! injection and display names are unaffected either way.

#![cfg(all(windows, target_arch = "x86"))]

use core::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::iat;
use crate::log;
use crate::render::slots;
use crate::render::{arm, capture, plan, shims};

/// Number of slots the engine fills.
const SLOT_COUNT: usize = slots::SLOTS.len();

/// The plug-in the engine is expected to load, as configured.
static PLUGIN: OnceLock<String> = OnceLock::new();
/// The plug-in's module handle, once it has been loaded.
static DRIVER_MODULE: AtomicUsize = AtomicUsize::new(0);
/// One bit per slot, set when the engine resolved that export.
static RESOLVED_MASK: AtomicU64 = AtomicU64::new(0);
/// The address the engine received for each slot.
static RESOLVED: [AtomicUsize; SLOT_COUNT] = [const { AtomicUsize::new(0) }; SLOT_COUNT];
/// Set when the table has been handled once.
static FINISHED: AtomicBool = AtomicBool::new(false);
/// Whether the configuration enables acceleration.
static ENABLED: AtomicBool = AtomicBool::new(false);
/// Whether the executable guard accepted the image.
static GUARD_OK: AtomicBool = AtomicBool::new(false);

static ORIGINAL_LOAD_LIBRARY: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_PROC_ADDRESS: AtomicUsize = AtomicUsize::new(0);

type LoadLibraryAFn = unsafe extern "system" fn(*const u8) -> *mut c_void;
type GetProcAddressFn = unsafe extern "system" fn(*mut c_void, *const u8) -> *mut c_void;

/// Installs both observation hooks on the executable.
///
/// # Safety
///
/// Must be called once, from `InitializeASI`, on the game's own process, after the
/// executable guard accepted the image.
pub unsafe fn install(module: *mut c_void, plugin: &str, enabled: bool, guard_ok: bool) -> bool {
    if module.is_null() || plugin.is_empty() {
        return false;
    }
    ENABLED.store(enabled, Ordering::SeqCst);
    GUARD_OK.store(guard_ok, Ordering::SeqCst);
    let _ = PLUGIN.set(plugin.to_ascii_lowercase());

    let load = unsafe {
        iat::hook_import(
            module,
            "KERNEL32.dll",
            "LoadLibraryA",
            load_library as *mut c_void,
        )
    };
    let resolve = unsafe {
        iat::hook_import(
            module,
            "KERNEL32.dll",
            "GetProcAddress",
            get_proc_address as *mut c_void,
        )
    };

    match (load, resolve) {
        (Ok(load), Ok(resolve)) => {
            ORIGINAL_LOAD_LIBRARY.store(load.original(), Ordering::SeqCst);
            ORIGINAL_GET_PROC_ADDRESS.store(resolve.original(), Ordering::SeqCst);
            log::info("renderer watch installed: LoadLibraryA and GetProcAddress are observed");
            true
        }
        (load, resolve) => {
            if let Err(error) = load {
                log::warn(format!("the LoadLibraryA hook is unavailable: {error}"));
            }
            if let Err(error) = resolve {
                log::warn(format!("the GetProcAddress hook is unavailable: {error}"));
            }
            log::warn("acceleration is refused: the plug-in load cannot be observed");
            false
        }
    }
}

/// Reads a NUL-terminated string of at most `limit` bytes.
fn read_c_string(pointer: *const u8, limit: usize) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    let mut bytes = Vec::with_capacity(limit);
    for offset in 0..limit {
        let byte = unsafe { *pointer.add(offset) };
        if byte == 0 {
            return String::from_utf8(bytes).ok();
        }
        bytes.push(byte);
    }
    None
}

/// The file name of a path, lowercased.
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase()
}

/// `LoadLibraryA`, observed.
///
/// # Safety
///
/// Reached only through the engine's import thunk.
unsafe extern "system" fn load_library(name: *const u8) -> *mut c_void {
    let original = ORIGINAL_LOAD_LIBRARY.load(Ordering::SeqCst);
    if original == 0 {
        return core::ptr::null_mut();
    }
    let call: LoadLibraryAFn = unsafe { core::mem::transmute(original) };
    let module = unsafe { call(name) };
    if !module.is_null()
        && let (Some(requested), Some(expected)) = (read_c_string(name, 260), PLUGIN.get())
        && file_name(&requested) == *expected
    {
        unsafe { observe(module) };
    }
    module
}

unsafe fn observe(module: *mut c_void) {
    let previous = DRIVER_MODULE.swap(module as usize, Ordering::SeqCst);
    if previous == module as usize {
        return;
    }
    if previous != 0 {
        // The engine loaded the plug-in again, so the table will be refilled and
        // the device it handed us belongs to the previous load. Everything built
        // on it is dropped, and the next resolve verifies the new table from
        // scratch: the file layer and the label hooks stay installed, only the
        // renderer state is rebuilt.
        log::info("renderer plug-in loaded again: re-verifying its dispatch table");
        RESOLVED_MASK.store(0, Ordering::SeqCst);
        for slot in &RESOLVED {
            slot.store(0, Ordering::SeqCst);
        }
        FINISHED.store(false, Ordering::SeqCst);
        unsafe { shims::reset() };
    }
    log::info(format!(
        "renderer plug-in observed at {module:p}; hooking its device creation"
    ));
    let attached = unsafe { capture::attach(module) };
    if !attached {
        log::warn("device capture did not attach; acceleration stays in compatibility mode");
    }
}

/// `GetProcAddress`, observed.
///
/// # Safety
///
/// Reached only through the engine's import thunk.
unsafe extern "system" fn get_proc_address(module: *mut c_void, name: *const u8) -> *mut c_void {
    let original = ORIGINAL_GET_PROC_ADDRESS.load(Ordering::SeqCst);
    if original == 0 {
        return core::ptr::null_mut();
    }
    let call: GetProcAddressFn = unsafe { core::mem::transmute(original) };
    let address = unsafe { call(module, name) };
    if !address.is_null()
        && module as usize == DRIVER_MODULE.load(Ordering::SeqCst)
        && let Some(requested) = read_c_string(name, 96)
        && let Some(index) = slots::SLOTS
            .iter()
            .position(|slot| slot.export() == requested)
    {
        RESOLVED[index].store(address as usize, Ordering::SeqCst);
        RESOLVED_MASK.fetch_or(1 << index, Ordering::SeqCst);
        if RESOLVED_MASK.load(Ordering::SeqCst).count_ones() as usize == SLOT_COUNT
            && !FINISHED.swap(true, Ordering::SeqCst)
        {
            unsafe { finish() };
        }
    }
    address
}

/// Verifies the filled table and takes over the entries this build draws through.
unsafe fn finish() {
    let resolve = |name: &str| -> Option<u32> {
        slots::SLOTS
            .iter()
            .position(|slot| slot.export() == name)
            .map(|index| RESOLVED[index].load(Ordering::SeqCst) as u32)
    };
    let in_module = |value: u32| unsafe { iat::module_of(value as usize) }.is_some();
    let inventory = slots::verify(
        |address| unsafe { slots::read(address) },
        resolve,
        |value| unsafe { iat::module_of(value as usize) }.map(|module| module as usize),
    );
    if inventory.is_complete() {
        log::info(format!("dispatch table verified: {}", inventory.report()));
    } else {
        log::warn(format!("dispatch table inventory: {}", inventory.report()));
    }
    for entry in inventory.foreign() {
        log::info(format!(
            "{} at {:#010X} holds a foreign thunk; forwarding through it",
            entry.name, entry.address
        ));
    }
    if !inventory.is_patchable() {
        log::error(
            "acceleration is refused: the dispatch table does not reproduce the plug-in's \
             exports, so no entry was replaced",
        );
        return;
    }
    // The resolver is passed in so every entry is checked against the plug-in
    // that is loaded now: a second `THRASH_opendll` refills the table, and the
    // same call repairs it.
    let installed = unsafe { shims::install(resolve, in_module) };
    if !installed {
        log::error("acceleration is refused: the dispatch table accepted no entry");
        return;
    }
    // The arm gates would find the table already theirs; say so once here.
    arm::note_armed();
    // Everything that decides the mode is known by now, so the session log states
    // it once, from the same function the tests exercise.
    log::info(
        mode(
            ENABLED.load(Ordering::SeqCst),
            GUARD_OK.load(Ordering::SeqCst),
        )
        .describe(),
    );
}

/// Records that the dispatch table was rewritten, and by which module's exports.
///
/// Used by the arm gates, which reach the table without observing the plug-in
/// load: the mode line and the device capture both ask the same two flags.
pub fn note_table_handled(module: *mut c_void) {
    DRIVER_MODULE.store(module as usize, Ordering::SeqCst);
    FINISHED.store(true, Ordering::SeqCst);
}

/// The decision the observed evidence supports right now.
#[must_use]
pub fn mode(enabled: bool, executable_verified: bool) -> plan::Mode {
    plan::decide(&plan::Evidence {
        enabled,
        executable_verified,
        driver_observed: DRIVER_MODULE.load(Ordering::SeqCst) != 0,
        table_resolved: FINISHED.load(Ordering::SeqCst),
        table_patchable: shims::is_installed(),
        device_ready: capture::is_ready(),
    })
}
