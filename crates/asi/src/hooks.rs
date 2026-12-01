//! Import hooks for the file layer.
//!
//! Three entry points are intercepted: `CreateFileA` rewrites package resources to
//! their package path, and `FindFirstFileA`/`FindNextFileA`/`FindClose` append the
//! packaged circuits to the engine's `GameData\Track\*.crp` listing.

use core::ffi::c_void;
use std::ffi::CString;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::find;
use crate::iat;
use crate::log;
use crate::vfs::{Resolution, VirtualFiles};

type CreateFileAFn = unsafe extern "system" fn(
    *const u8,
    u32,
    u32,
    *mut c_void,
    u32,
    u32,
    *mut c_void,
) -> *mut c_void;

static ORIGINAL_CREATE_FILE_A: AtomicUsize = AtomicUsize::new(0);
static FILES: OnceLock<VirtualFiles> = OnceLock::new();
static CRP_ENTRIES: OnceLock<Vec<(String, u32)>> = OnceLock::new();

/// Installed hooks, kept for the startup log.
#[derive(Debug, Default)]
pub struct Installed {
    pub create_file: bool,
    pub find: bool,
}

/// Installs the file layer for `files` in the running executable.
///
/// # Safety
///
/// Must be called once, from `InitializeASI`, on the game's own process.
pub unsafe fn install(module: *mut c_void, files: VirtualFiles) -> Installed {
    let entries = files.crp_files();
    let _ = CRP_ENTRIES.set(entries);
    let _ = FILES.set(files);
    let mut installed = Installed::default();

    match unsafe {
        iat::hook_import(
            module,
            "KERNEL32.dll",
            "CreateFileA",
            create_file_hook as *mut c_void,
        )
    } {
        Ok(slot) => {
            ORIGINAL_CREATE_FILE_A.store(slot.original(), Ordering::SeqCst);
            installed.create_file = true;
        }
        Err(error) => log::error(format!("CreateFileA hook is unavailable: {error}")),
    }

    let first = unsafe {
        iat::hook_import(
            module,
            "KERNEL32.dll",
            "FindFirstFileA",
            find_first_file_hook as *mut c_void,
        )
    };
    let next = unsafe {
        iat::hook_import(
            module,
            "KERNEL32.dll",
            "FindNextFileA",
            find_next_file_hook as *mut c_void,
        )
    };
    let close = unsafe {
        iat::hook_import(
            module,
            "KERNEL32.dll",
            "FindClose",
            find_close_hook as *mut c_void,
        )
    };
    match (first, next, close) {
        (Ok(first), Ok(next), Ok(close)) => {
            find::store(
                first.original(),
                next.original(),
                close.original(),
                resolve_set_last_error(),
            );
            installed.find = true;
        }
        (first, next, close) => log::warn(format!(
            "track enumeration hooks unavailable (first={}, next={}, close={})",
            first.is_ok(),
            next.is_ok(),
            close.is_ok()
        )),
    }

    installed
}

fn original_create_file_a() -> CreateFileAFn {
    unsafe { core::mem::transmute(ORIGINAL_CREATE_FILE_A.load(Ordering::SeqCst)) }
}

unsafe extern "system" fn create_file_hook(
    name: *const u8,
    desired_access: u32,
    share_mode: u32,
    security: *mut c_void,
    disposition: u32,
    attributes: u32,
    template: *mut c_void,
) -> *mut c_void {
    let original = original_create_file_a();
    if name.is_null() {
        return unsafe {
            original(
                name,
                desired_access,
                share_mode,
                security,
                disposition,
                attributes,
                template,
            )
        };
    }
    let Some(files) = FILES.get() else {
        return unsafe {
            original(
                name,
                desired_access,
                share_mode,
                security,
                disposition,
                attributes,
                template,
            )
        };
    };

    let requested = unsafe { read_c_string(name) };
    match files.resolve(&requested) {
        Resolution::Package(id, path) => {
            let Ok(target) = CString::new(path.to_string_lossy().as_bytes()) else {
                log::warn(format!(
                    "package path for '{requested}' is not a valid C string"
                ));
                return unsafe {
                    original(
                        name,
                        desired_access,
                        share_mode,
                        security,
                        disposition,
                        attributes,
                        template,
                    )
                };
            };
            let handle = unsafe {
                original(
                    target.as_ptr().cast(),
                    desired_access,
                    share_mode,
                    security,
                    disposition,
                    attributes,
                    template,
                )
            };
            if log::trace_enabled() {
                log::trace(format!(
                    "open     package   '{requested}' -> '{}'",
                    path.display()
                ));
            }
            let _ = id;
            handle
        }
        Resolution::PassThrough(kind) => {
            if log::trace_enabled() {
                let disposition = match disposition {
                    1 => "new",
                    2 => "create-always",
                    3 => "open-existing",
                    4 => "open-always",
                    5 => "truncate",
                    _ => "other",
                };
                log::trace(format!(
                    "open {:<9} {:<15} '{}'",
                    kind.label(),
                    disposition,
                    requested
                ));
            }
            unsafe {
                original(
                    name,
                    desired_access,
                    share_mode,
                    security,
                    disposition,
                    attributes,
                    template,
                )
            }
        }
    }
}

unsafe extern "system" fn find_first_file_hook(
    pattern: *const u8,
    data: *mut c_void,
) -> *mut c_void {
    let entries = CRP_ENTRIES.get().map(Vec::as_slice).unwrap_or(&[]);
    unsafe { find::find_first(pattern, data, entries) }
}

unsafe extern "system" fn find_next_file_hook(handle: *mut c_void, data: *mut c_void) -> i32 {
    unsafe { find::find_next(handle, data) }
}

unsafe extern "system" fn find_close_hook(handle: *mut c_void) -> i32 {
    unsafe { find::find_close(handle) }
}

/// Resolves `SetLastError` without touching the import table.
fn resolve_set_last_error() -> usize {
    unsafe extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    static KERNEL32: &[u8] = b"kernel32.dll\0";
    static SET_LAST_ERROR: &[u8] = b"SetLastError\0";
    let kernel = unsafe { GetModuleHandleA(KERNEL32.as_ptr()) };
    if kernel.is_null() {
        return 0;
    }
    unsafe { GetProcAddress(kernel, SET_LAST_ERROR.as_ptr()) as usize }
}

unsafe fn read_c_string(text: *const u8) -> String {
    let mut length = 0_usize;
    while length < 1024 {
        if unsafe { core::ptr::read_unaligned(text.add(length)) } == 0 {
            break;
        }
        length += 1;
    }
    let bytes = unsafe { core::slice::from_raw_parts(text, length) };
    String::from_utf8_lossy(bytes).into_owned()
}
