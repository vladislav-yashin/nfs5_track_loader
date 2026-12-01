//! Device capture.
//!
//! The device belongs to the renderer plug-in, not to the engine: `Porsche.exe`
//! imports `DirectDrawCreate` and never sees an `ID3D11Device`. The plug-in creates
//! one through `d3d11.dll`, from its own import table, and that thunk is what this
//! module replaces. The plug-in stays byte-identical on disk; only its in-memory
//! import thunk changes.
//!
//! How the plug-in reaches its device was measured rather than assumed. Parsing
//! the installed `drivers\dx11z.DLL` (215 552 bytes, PE32, read-only, imports at
//! RVA `0x3294C`) shows exactly one `d3d11.dll` import:
//!
//! | library | entries | of interest |
//! | --- | --- | --- |
//! | `d3d11.dll` | 1 | `D3D11CreateDevice` |
//! | `KERNEL32.dll` | 87 | `GetProcAddress`, `LoadLibraryA`, `LoadLibraryExW` |
//! | `USER32.dll` | 15 | window and monitor calls |
//!
//! It does **not** import `D3D11CreateDeviceAndSwapChain`, and the string does not
//! occur in the file at all: it creates the device with `D3D11CreateDevice` and
//! obtains the swap chain from the device's DXGI factory (no `CreateDXGIFactory`
//! import either, so that is COM). A capture that only hooked
//! `D3D11CreateDeviceAndSwapChain` therefore had nothing to attach to, which is
//! what the owner's session showed.
//!
//! The middleware's own driver source confirms the parse (owner-provided,
//! <https://github.com/iArtorias/nfs5_enhanced>, commit `a6a89826`, retrieved
//! 2026-12-01): `Driver::CreateDevice` calls `::D3D11CreateDevice` directly with
//! `D3D_DRIVER_TYPE_HARDWARE` and the `11_0, 10_1, 10_0` feature levels
//! (`drivers/dx11/src/driver.cpp:441`), and `Driver::CreateSwapChain` builds an
//! `IDXGIFactory2` from that device (`driver.cpp:853` onward).
//!
//! Three routes are therefore installed, each independently:
//!
//! 1. `D3D11CreateDevice` in the plug-in's `d3d11.dll` import - the route this
//!    plug-in uses, and the one that captures the device, context and feature level;
//! 2. `D3D11CreateDeviceAndSwapChain` in the same import table - kept because it is
//!    also the way another plug-in build may do it, and it captures the swap chain;
//! 3. `GetProcAddress` in the plug-in's `KERNEL32.dll` import, so a device entry the
//!    plug-in resolves at run time is answered with this build's wrapper instead of
//!    the raw function. A plug-in that imports neither static entry but resolves one
//!    dynamically still gets captured.
//!
//! An entry detour inside the system `d3d11.dll` is never installed: the sanctioned
//! interception is the plug-in's own import table, and patching a system module's
//! code would outlive this process on other software's terms.
//!
//! The swap chain is not required: the accelerated path draws inside the driver's
//! own frame, on whatever render target the driver has bound, and the logical frame
//! comes from `setvideomode@12`. When the device is created with
//! `D3D11CreateDevice`, the swap chain belongs to the plug-in's DXGI factory and is
//! not reachable without hooking a COM interface, so it stays unknown and only the
//! target format is reported as such.
//!
//! A failed capture is not an error the player sees: it switches the accelerated
//! path to compatibility mode, where everything renders exactly as it does today.

#![cfg(all(windows, target_arch = "x86"))]

use core::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::iat;
use crate::log;
use crate::render::d3d11::{self, Com};

/// The `D3D11CreateDeviceAndSwapChain` import is hooked.
const ROUTE_SWAP_CHAIN: usize = 0b001;
/// The `D3D11CreateDevice` import is hooked.
const ROUTE_DEVICE: usize = 0b010;
/// The plug-in's `GetProcAddress` import is hooked.
const ROUTE_DYNAMIC: usize = 0b100;

/// Which routes are installed, for the module named below.
static ROUTES: AtomicUsize = AtomicUsize::new(0);
/// The module whose import table was hooked, so a second load is hooked again.
static HOOKED_MODULE: AtomicUsize = AtomicUsize::new(0);

/// The function the plug-in imported before each hook.
static ORIGINAL_SWAP_CHAIN: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DEVICE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_PROC_ADDRESS: AtomicUsize = AtomicUsize::new(0);
/// The functions the plug-in resolved at run time, when it does that instead.
static DYNAMIC_SWAP_CHAIN: AtomicUsize = AtomicUsize::new(0);
static DYNAMIC_DEVICE: AtomicUsize = AtomicUsize::new(0);

/// The captured objects, kept for the process lifetime.
static DEVICE: AtomicUsize = AtomicUsize::new(0);
static CONTEXT: AtomicUsize = AtomicUsize::new(0);
static SWAP_CHAIN: AtomicUsize = AtomicUsize::new(0);
/// `D3D_FEATURE_LEVEL` of the captured device.
static FEATURE_LEVEL: AtomicU32 = AtomicU32::new(0);
/// `DXGI_FORMAT` of the swap chain's buffer.
static TARGET_FORMAT: AtomicU32 = AtomicU32::new(d3d11::format::UNKNOWN);

type CreateDeviceAndSwapChainFn = unsafe extern "system" fn(
    *mut c_void,      // IDXGIAdapter *
    u32,              // D3D_DRIVER_TYPE
    *mut c_void,      // HMODULE Software
    u32,              // UINT Flags
    *const u32,       // const D3D_FEATURE_LEVEL *
    u32,              // UINT FeatureLevels
    u32,              // UINT SDKVersion
    *const c_void,    // const DXGI_SWAP_CHAIN_DESC *
    *mut *mut c_void, // IDXGISwapChain **
    *mut *mut c_void, // ID3D11Device **
    *mut u32,         // D3D_FEATURE_LEVEL *
    *mut *mut c_void, // ID3D11DeviceContext **
) -> i32;

type CreateDeviceFn = unsafe extern "system" fn(
    *mut c_void,      // IDXGIAdapter *
    u32,              // D3D_DRIVER_TYPE
    *mut c_void,      // HMODULE Software
    u32,              // UINT Flags
    *const u32,       // const D3D_FEATURE_LEVEL *
    u32,              // UINT FeatureLevels
    u32,              // UINT SDKVersion
    *mut *mut c_void, // ID3D11Device **
    *mut u32,         // D3D_FEATURE_LEVEL *
    *mut *mut c_void, // ID3D11DeviceContext **
) -> i32;

type GetProcAddressFn = unsafe extern "system" fn(*mut c_void, *const u8) -> *mut c_void;

/// Hooks every route the plug-in offers for reaching `d3d11.dll`.
///
/// # Safety
///
/// `module` must be the loaded renderer plug-in, and the call must happen after
/// the executable guard accepted the image and before the plug-in creates its
/// device.
pub unsafe fn attach(module: *mut c_void) -> bool {
    if module.is_null() {
        return false;
    }
    // A second plug-in load is a different module with its own import table, so
    // the hooks are applied again rather than assumed to be in place.
    if ROUTES.load(Ordering::SeqCst) != 0 && HOOKED_MODULE.load(Ordering::SeqCst) == module as usize
    {
        return true;
    }

    let mut routes = 0_usize;
    match unsafe {
        iat::hook_import(
            module,
            "d3d11.dll",
            "D3D11CreateDevice",
            create_device as *mut c_void,
        )
    } {
        Ok(slot) => {
            ORIGINAL_DEVICE.store(slot.original(), Ordering::SeqCst);
            routes |= ROUTE_DEVICE;
            log::info(
                "device capture: the plug-in's D3D11CreateDevice is hooked (it creates its swap \
                 chain from the device's own DXGI factory)",
            );
        }
        Err(error) => {
            if log::trace_enabled() {
                log::trace(format!(
                    "device capture: the plug-in does not import D3D11CreateDevice ({error})"
                ));
            }
        }
    }
    match unsafe {
        iat::hook_import(
            module,
            "d3d11.dll",
            "D3D11CreateDeviceAndSwapChain",
            create_device_and_swap_chain as *mut c_void,
        )
    } {
        Ok(slot) => {
            ORIGINAL_SWAP_CHAIN.store(slot.original(), Ordering::SeqCst);
            routes |= ROUTE_SWAP_CHAIN;
            log::info("device capture: the plug-in's D3D11CreateDeviceAndSwapChain is hooked");
        }
        Err(error) => {
            if log::trace_enabled() {
                log::trace(format!(
                    "device capture: the plug-in does not import D3D11CreateDeviceAndSwapChain \
                     ({error})"
                ));
            }
        }
    }
    match unsafe {
        iat::hook_import(
            module,
            "KERNEL32.dll",
            "GetProcAddress",
            get_proc_address as *mut c_void,
        )
    } {
        Ok(slot) => {
            ORIGINAL_GET_PROC_ADDRESS.store(slot.original(), Ordering::SeqCst);
            routes |= ROUTE_DYNAMIC;
            log::info(
                "device capture: the plug-in's GetProcAddress is hooked, so a device entry it \
                 resolves at run time is captured too",
            );
        }
        Err(error) => {
            if log::trace_enabled() {
                log::trace(format!(
                    "device capture: the plug-in's GetProcAddress is not hookable ({error})"
                ));
            }
        }
    }

    ROUTES.store(routes, Ordering::SeqCst);
    HOOKED_MODULE.store(module as usize, Ordering::SeqCst);

    // What the plug-in actually imports, so a capture that does not attach can be
    // diagnosed from the log instead of from another guess.
    let imports = unsafe { iat::import_report(module, 8) };
    if log::trace_enabled() {
        for line in &imports {
            log::trace(format!("plug-in import: {line}"));
        }
    }
    if routes == 0 {
        let d3d11 = imports
            .iter()
            .find(|line| line.to_ascii_lowercase().starts_with("d3d11.dll"))
            .map_or_else(
                || "the plug-in imports nothing from d3d11.dll".to_owned(),
                Clone::clone,
            );
        log::warn(format!(
            "device capture is unavailable: the plug-in imports none of D3D11CreateDevice, \
             D3D11CreateDeviceAndSwapChain or GetProcAddress ({d3d11}); acceleration stays off"
        ));
    }
    routes != 0
}

fn read_original(slot: &AtomicUsize) -> usize {
    slot.load(Ordering::SeqCst)
}

/// The real `D3D11CreateDevice`, whether the plug-in imported it or resolved it.
fn real_create_device() -> usize {
    let dynamic = read_original(&DYNAMIC_DEVICE);
    if dynamic != 0 {
        dynamic
    } else {
        read_original(&ORIGINAL_DEVICE)
    }
}

/// The real `D3D11CreateDeviceAndSwapChain`, whether imported or resolved.
fn real_create_device_and_swap_chain() -> usize {
    let dynamic = read_original(&DYNAMIC_SWAP_CHAIN);
    if dynamic != 0 {
        dynamic
    } else {
        read_original(&ORIGINAL_SWAP_CHAIN)
    }
}

/// The replacement installed for `D3D11CreateDeviceAndSwapChain`.
///
/// # Safety
///
/// Reached only through the plug-in's call, with the argument list the imported
/// function declares.
unsafe extern "system" fn create_device_and_swap_chain(
    adapter: *mut c_void,
    driver_type: u32,
    software: *mut c_void,
    flags: u32,
    levels: *const u32,
    level_count: u32,
    sdk_version: u32,
    swap_chain_desc: *const c_void,
    swap_chain: *mut *mut c_void,
    device: *mut *mut c_void,
    feature_level: *mut u32,
    context: *mut *mut c_void,
) -> i32 {
    let original = real_create_device_and_swap_chain();
    if original == 0 {
        return -1;
    }
    let call: CreateDeviceAndSwapChainFn = unsafe { core::mem::transmute(original) };
    let result = unsafe {
        call(
            adapter,
            driver_type,
            software,
            flags,
            levels,
            level_count,
            sdk_version,
            swap_chain_desc,
            swap_chain,
            device,
            feature_level,
            context,
        )
    };
    if result < 0 {
        log::warn(format!(
            "device capture: the plug-in's device creation failed ({result:#010X})"
        ));
        return result;
    }
    unsafe {
        capture_objects(
            read_pointer(device),
            read_pointer(context),
            read_pointer(swap_chain),
            feature_level,
            "D3D11CreateDeviceAndSwapChain",
        )
    };
    result
}

/// The replacement installed for `D3D11CreateDevice`, the route this plug-in uses.
///
/// # Safety
///
/// Reached only through the plug-in's call, with the argument list the imported
/// function declares.
unsafe extern "system" fn create_device(
    adapter: *mut c_void,
    driver_type: u32,
    software: *mut c_void,
    flags: u32,
    levels: *const u32,
    level_count: u32,
    sdk_version: u32,
    device: *mut *mut c_void,
    feature_level: *mut u32,
    context: *mut *mut c_void,
) -> i32 {
    let original = real_create_device();
    if original == 0 {
        return -1;
    }
    let call: CreateDeviceFn = unsafe { core::mem::transmute(original) };
    let result = unsafe {
        call(
            adapter,
            driver_type,
            software,
            flags,
            levels,
            level_count,
            sdk_version,
            device,
            feature_level,
            context,
        )
    };
    if result < 0 {
        log::warn(format!(
            "device capture: the plug-in's device creation failed ({result:#010X})"
        ));
        return result;
    }
    unsafe {
        capture_objects(
            read_pointer(device),
            read_pointer(context),
            0,
            feature_level,
            "D3D11CreateDevice",
        )
    };
    result
}

/// The replacement installed for the plug-in's `GetProcAddress`.
///
/// A plug-in that resolves a device entry at run time is answered with this
/// build's wrapper, which then forwards to the address the loader returned.
///
/// # Safety
///
/// Reached only through the plug-in's call, with the argument list the imported
/// function declares.
unsafe extern "system" fn get_proc_address(module: *mut c_void, name: *const u8) -> *mut c_void {
    let original = read_original(&ORIGINAL_GET_PROC_ADDRESS);
    if original == 0 {
        return core::ptr::null_mut();
    }
    let call: GetProcAddressFn = unsafe { core::mem::transmute(original) };
    let address = unsafe { call(module, name) };
    if address.is_null() {
        return address;
    }
    let Some(requested) = read_c_string(name, 96) else {
        return address;
    };
    match requested.as_str() {
        "D3D11CreateDeviceAndSwapChain" => {
            DYNAMIC_SWAP_CHAIN.store(address as usize, Ordering::SeqCst);
            log::info(
                "device capture: the plug-in resolved D3D11CreateDeviceAndSwapChain at run time; \
                 its call is captured",
            );
            create_device_and_swap_chain as *mut c_void
        }
        "D3D11CreateDevice" => {
            DYNAMIC_DEVICE.store(address as usize, Ordering::SeqCst);
            log::info(
                "device capture: the plug-in resolved D3D11CreateDevice at run time; its call is \
                 captured",
            );
            create_device as *mut c_void
        }
        _ => address,
    }
}

/// Records the objects the plug-in just created and states them in the log.
///
/// # Safety
///
/// The pointers must be the ones the creation call just filled in, and
/// `feature_level` the out-parameter of that call.
unsafe fn capture_objects(
    device: usize,
    context: usize,
    swap_chain: usize,
    feature_level: *mut u32,
    route: &str,
) {
    // The references belong to the plug-in: the capture keeps the addresses
    // without taking a reference, so releasing them stays the plug-in's business.
    DEVICE.store(device, Ordering::SeqCst);
    CONTEXT.store(context, Ordering::SeqCst);
    SWAP_CHAIN.store(swap_chain, Ordering::SeqCst);
    if !feature_level.is_null() {
        FEATURE_LEVEL.store(unsafe { *feature_level }, Ordering::SeqCst);
    }
    let format = unsafe { swap_chain_format(swap_chain) };
    TARGET_FORMAT.store(format, Ordering::SeqCst);
    log::info(format!(
        "device capture: device {device:#010X}, context {context:#010X}, swap chain \
         {swap_chain:#010X}, feature level {:#06X}, target format {format:#04X} (through {route})",
        FEATURE_LEVEL.load(Ordering::SeqCst)
    ));
}

unsafe fn read_pointer(slot: *mut *mut c_void) -> usize {
    if slot.is_null() {
        return 0;
    }
    (unsafe { *slot }) as usize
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

/// Reads the swap chain buffer's `DXGI_FORMAT`.
unsafe fn swap_chain_format(swap_chain: usize) -> u32 {
    if swap_chain == 0 {
        return d3d11::format::UNKNOWN;
    }
    unsafe { d3d11::swap_chain_buffer_format(Com(swap_chain as *mut c_void)) }
}

/// The captured device and its immediate context, when capture succeeded.
#[must_use]
pub fn captured() -> Option<(Com, Com)> {
    let device = DEVICE.load(Ordering::SeqCst);
    let context = CONTEXT.load(Ordering::SeqCst);
    if device == 0 || context == 0 {
        return None;
    }
    Some((Com(device as *mut c_void), Com(context as *mut c_void)))
}

/// The feature level of the captured device.
#[must_use]
pub fn feature_level() -> u32 {
    FEATURE_LEVEL.load(Ordering::SeqCst)
}

/// The format of the captured swap chain's buffer, or `UNKNOWN` when the swap
/// chain belongs to the plug-in's own DXGI factory.
#[must_use]
pub fn target_format() -> u32 {
    TARGET_FORMAT.load(Ordering::SeqCst)
}

/// `true` when a route is hooked and a device and context were captured.
///
/// The swap chain is not part of the condition: a plug-in that creates its device
/// with `D3D11CreateDevice` keeps its swap chain to itself, and the accelerated
/// path does not need it.
#[must_use]
pub fn is_ready() -> bool {
    ROUTES.load(Ordering::SeqCst) != 0 && captured().is_some()
}
