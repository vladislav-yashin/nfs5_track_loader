//! Import hooks for the file layer.
//!
//! Three entry points are intercepted: `CreateFileA` rewrites package resources to
//! their package path, and `FindFirstFileA`/`FindNextFileA`/`FindClose` append the
//! packaged circuits to the engine's `GameData\Track\*.crp` listing.

use core::ffi::c_void;
use std::ffi::CString;
use std::os::windows::io::IntoRawHandle;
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
static RENDER_PACKAGE: AtomicUsize = AtomicUsize::new(usize::MAX);

#[repr(C)]
pub(crate) struct RenderPackagePaths {
    geometry: *const u16,
    textures: *const u16,
}

/// Returns one snapshot of the loader's current eligible package. Both paths
/// are zero-terminated and remain allocated for the lifetime of the ASI.
/// A separate backend must still verify that its draw belongs to the mapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn NFS5TrackRenderPackageV1(out: *mut RenderPackagePaths) -> i32 {
    if out.is_null() {
        return 0;
    }
    let active = RENDER_PACKAGE.load(Ordering::Acquire);
    let Some(paths) = FILES.get().and_then(|files| files.render_paths(active)) else {
        return 0;
    };
    unsafe {
        out.write(RenderPackagePaths {
            geometry: paths.geometry.as_ptr(),
            textures: paths.textures.as_ptr(),
        });
    }
    1
}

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

fn external_texture_view_armed() -> bool {
    unsafe extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    unsafe {
        let module = GetModuleHandleA(c"nfs5_external_track.asi".as_ptr().cast());
        if module.is_null() {
            return false;
        }
        let entry = GetProcAddress(
            module,
            c"NFS5ExternalTrackNativeTextureViewV1".as_ptr().cast(),
        );
        if entry.is_null() {
            return false;
        }
        let armed: extern "C" fn() -> i32 = core::mem::transmute(entry);
        armed() != 0
    }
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
            if desired_access == 0x8000_0000
                && disposition == 3
                && requested
                    .as_bytes()
                    .last_chunk::<4>()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(b".fsh"))
                && files.permits_texture_view(&id, &path)
                && external_texture_view_armed()
            {
                match crate::track_fsh::native_texture_view(&path) {
                    Ok(Some(file)) => {
                        let bytes = file.metadata().map_or(0, |metadata| metadata.len());
                        log::info(format!(
                            "native FSH view prepared for package '{id}' ({bytes} bytes)"
                        ));
                        return file.into_raw_handle();
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log::warn(format!(
                            "native FSH view unavailable for package '{id}': {error}"
                        ));
                    }
                }
            }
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
            if handle as isize != -1 && requested.to_ascii_lowercase().ends_with(".crp") {
                let active = files.render_index(&id);
                RENDER_PACKAGE.store(active.unwrap_or(usize::MAX), Ordering::Release);
                crate::render::shims::select_track(active.is_some());
                crate::render::pre_gather::select_track(true);
                crate::render::projection_batch::select_track(active.is_some());
                crate::render::mesh_profile::select_track(true);
                crate::render::append_shadow::select_track(active.is_some());
                crate::render::mapped_track::observe_package_open(handle, &id);
            }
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
            let handle = unsafe {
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
            if handle as isize != -1
                && kind == crate::vfs::RequestKind::Track
                && requested.to_ascii_lowercase().ends_with(".crp")
            {
                RENDER_PACKAGE.store(usize::MAX, Ordering::Release);
                crate::render::shims::select_track(false);
                crate::render::pre_gather::select_track(false);
                crate::render::projection_batch::select_track(false);
                crate::render::mesh_profile::select_track(false);
                crate::render::append_shadow::select_track(false);
                crate::render::mapped_track::observe_stock_open();
            }
            handle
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
