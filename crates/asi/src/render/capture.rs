//! Device capture.
//!
//! The device belongs to the renderer plug-in, not to the engine: `Porsche.exe`
//! imports `DirectDrawCreate` and never sees a `ID3D11Device`. The plug-in creates
//! one through `D3D11CreateDeviceAndSwapChain` from `d3d11.dll`, so the plug-in's
//! own import of that function is replaced. The plug-in stays byte-identical on
//! disk; only its in-memory import thunk changes.
//!
//! A failed capture is not an error the player sees: it switches the accelerated
//! path to compatibility mode, where everything renders exactly as it does today.

#![cfg(all(windows, target_arch = "x86"))]

use core::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::iat;
use crate::log;
use crate::render::d3d11::{self, Com};

const HOOKED: usize = 1;

/// Whether the plug-in's import has been replaced.
static ATTACHED: AtomicUsize = AtomicUsize::new(0);
/// The function the plug-in imported before the hook.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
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

/// Replaces the plug-in's import of `D3D11CreateDeviceAndSwapChain`.
///
/// # Safety
///
/// `module` must be the loaded renderer plug-in, and the call must happen after
/// the executable guard accepted the image.
pub unsafe fn attach(module: *mut c_void) -> bool {
    if module.is_null() {
        return false;
    }
    if ATTACHED.load(Ordering::SeqCst) == HOOKED {
        return true;
    }
    match unsafe {
        iat::hook_import(
            module,
            "d3d11.dll",
            "D3D11CreateDeviceAndSwapChain",
            hook as *mut c_void,
        )
    } {
        Ok(slot) => {
            ORIGINAL.store(slot.original(), Ordering::SeqCst);
            ATTACHED.store(HOOKED, Ordering::SeqCst);
            log::info("device capture: the plug-in's D3D11CreateDeviceAndSwapChain is hooked");
            true
        }
        Err(error) => {
            log::warn(format!(
                "device capture is unavailable ({error}); acceleration stays off"
            ));
            false
        }
    }
}

/// The replacement installed in the plug-in's import table.
///
/// # Safety
///
/// Reached only through the plug-in's call, with the argument list the imported
/// function declares.
unsafe extern "system" fn hook(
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
    let original = ORIGINAL.load(Ordering::SeqCst);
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

    let created_swap_chain = unsafe { read_pointer(swap_chain) };
    let created_device = unsafe { read_pointer(device) };
    let created_context = unsafe { read_pointer(context) };
    // The references belong to the plug-in: the capture keeps the addresses
    // without taking a reference, so releasing them stays the plug-in's business.
    SWAP_CHAIN.store(created_swap_chain, Ordering::SeqCst);
    DEVICE.store(created_device, Ordering::SeqCst);
    CONTEXT.store(created_context, Ordering::SeqCst);
    if !feature_level.is_null() {
        FEATURE_LEVEL.store(unsafe { *feature_level }, Ordering::SeqCst);
    }
    let format = unsafe { swap_chain_format(created_swap_chain) };
    TARGET_FORMAT.store(format, Ordering::SeqCst);

    log::info(format!(
        "device capture: device {created_device:#010X}, context {created_context:#010X}, \
         swap chain {created_swap_chain:#010X}, feature level {:#06X}, target format {format:#04X}",
        FEATURE_LEVEL.load(Ordering::SeqCst)
    ));
    result
}

unsafe fn read_pointer(slot: *mut *mut c_void) -> usize {
    if slot.is_null() {
        return 0;
    }
    (unsafe { *slot }) as usize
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

/// The captured swap chain, when capture succeeded.
#[must_use]
pub fn swap_chain() -> Option<Com> {
    let chain = SWAP_CHAIN.load(Ordering::SeqCst);
    (chain != 0).then_some(Com(chain as *mut c_void))
}

/// The feature level of the captured device.
#[must_use]
pub fn feature_level() -> u32 {
    FEATURE_LEVEL.load(Ordering::SeqCst)
}

/// The format of the captured swap chain's buffer.
#[must_use]
pub fn target_format() -> u32 {
    TARGET_FORMAT.load(Ordering::SeqCst)
}

/// The size of the captured swap chain's buffer, which is the logical frame the
/// accelerated path maps into when the configuration says `auto`.
#[must_use]
pub fn target_size() -> Option<(u32, u32)> {
    let chain = swap_chain()?;
    let mut buffer = Com::NULL;
    let result = unsafe { chain.swap_chain_buffer(0, &d3d11::IID_ID3D11_TEXTURE2D, &mut buffer) };
    if result != d3d11::S_OK || buffer.is_null() {
        return None;
    }
    let desc = unsafe { buffer.texture_desc() };
    unsafe { buffer.release() };
    (desc.width > 0 && desc.height > 0).then_some((desc.width, desc.height))
}

/// `true` when a device, context and swap chain were all captured.
#[must_use]
pub fn is_ready() -> bool {
    ATTACHED.load(Ordering::SeqCst) == HOOKED && captured().is_some()
}
