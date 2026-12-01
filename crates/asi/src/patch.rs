//! Call-site and entry-point redirection.
//!
//! Some injection points are plain `call rel32` instructions. Rewriting the
//! relative target lets the loader run its own code before or after the original
//! without relocating a function prologue. Every patch verifies that the site
//! still calls the expected function and leaves the site untouched on any doubt.
//!
//! A function whose prologue is five bytes long is redirected at its entry
//! instead: the first instruction becomes a jump to a stub that re-runs the
//! displaced instructions and resumes the original body.

use core::ffi::c_void;

use crate::iat;

const OPCODE_CALL_REL32: u8 = 0xE8;
const OPCODE_JMP_REL32: u8 = 0xE9;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;

unsafe extern "system" {
    fn VirtualProtect(address: *mut c_void, size: usize, new_protect: u32, old: *mut u32) -> i32;
}

/// A redirected call site.
#[derive(Debug, Clone, Copy)]
pub struct CallSite {
    /// Address of the `call` instruction.
    pub site: usize,
    /// Function the site called before the patch.
    pub original_target: usize,
}

/// Points a `call rel32` site at `target`, after checking that it currently
/// reaches `expected`.
///
/// # Safety
///
/// `site` must point into executable memory of the running game image.
pub unsafe fn redirect(site: usize, expected: usize, target: usize) -> Result<CallSite, String> {
    let current = unsafe { core::slice::from_raw_parts(site as *const u8, 5) };
    if current[0] != OPCODE_CALL_REL32 {
        return Err(format!(
            "site {site:#010X} starts with {:#04X}, not a relative call",
            current[0]
        ));
    }
    let relative = i32::from_le_bytes(current[1..5].try_into().expect("four bytes"));
    let original_target = (site as i64 + 5 + i64::from(relative)) as usize;
    if original_target != expected {
        return Err(format!(
            "site {site:#010X} calls {original_target:#010X}, expected {expected:#010X}"
        ));
    }

    let distance = target as i64 - (site as i64 + 5);
    let relative = i32::try_from(distance)
        .map_err(|_| format!("target {target:#010X} is out of reach from {site:#010X}"))?;

    let mut old = 0_u32;
    let ok = unsafe { VirtualProtect(site as *mut c_void, 5, PAGE_EXECUTE_READWRITE, &mut old) };
    if ok == 0 {
        return Err(format!("site {site:#010X} is not writable"));
    }
    let patched = unsafe { core::slice::from_raw_parts_mut(site as *mut u8, 5) };
    patched[0] = OPCODE_CALL_REL32;
    patched[1..5].copy_from_slice(&relative.to_le_bytes());
    let mut ignored = 0_u32;
    unsafe { VirtualProtect(site as *mut c_void, 5, old, &mut ignored) };

    Ok(CallSite {
        site,
        original_target,
    })
}

/// Redirects a five-byte function prologue at `address` to `target`.
///
/// The stub that receives the jump re-runs the displaced instructions and
/// resumes the original body at `address + 5`, so the redirect only answers what
/// it knows and leaves every other call on the engine's own path.
///
/// # Safety
///
/// `address` must point into executable memory of the running game image.
pub unsafe fn redirect_entry(
    address: usize,
    expected: &[u8; 5],
    target: usize,
) -> Result<(), String> {
    if !iat::is_readable(address, 5) {
        return Err(format!("entry {address:#010X} is not readable"));
    }
    let current = unsafe { core::slice::from_raw_parts(address as *const u8, 5) };
    if current != expected.as_slice() {
        return Err(format!(
            "entry {address:#010X} starts with {current:02X?}, expected {expected:02X?}"
        ));
    }

    let distance = target as i64 - (address as i64 + 5);
    let relative = i32::try_from(distance)
        .map_err(|_| format!("target {target:#010X} is out of reach from {address:#010X}"))?;

    let mut old = 0_u32;
    let ok = unsafe { VirtualProtect(address as *mut c_void, 5, PAGE_EXECUTE_READWRITE, &mut old) };
    if ok == 0 {
        return Err(format!("entry {address:#010X} is not writable"));
    }
    let patched = unsafe { core::slice::from_raw_parts_mut(address as *mut u8, 5) };
    patched[0] = OPCODE_JMP_REL32;
    patched[1..5].copy_from_slice(&relative.to_le_bytes());
    let mut ignored = 0_u32;
    unsafe { VirtualProtect(address as *mut c_void, 5, old, &mut ignored) };

    Ok(())
}

/// Reads the dword at a game address.
///
/// # Safety
///
/// `address` must be readable in the game image.
pub unsafe fn read_u32(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

/// Writes the dword at a game address.
///
/// # Safety
///
/// `address` must be writable.
pub unsafe fn write_u32(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) };
}
