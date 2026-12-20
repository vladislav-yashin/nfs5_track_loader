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

use crate::trampoline::{displacement, verify_prologue};

const OPCODE_CALL_REL32: u8 = 0xE8;
const OPCODE_JMP_REL32: u8 = 0xE9;
const OPCODE_NOP: u8 = 0x90;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;

unsafe extern "system" {
    fn VirtualProtect(address: *mut c_void, size: usize, new_protect: u32, old: *mut u32) -> i32;
    fn ReadProcessMemory(
        process: *mut c_void,
        address: *const c_void,
        buffer: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize) -> i32;
}

/// Copies the bytes at a game address into `buffer` without faulting.
///
/// The loader also runs outside the game, where an anchor can fall into a page
/// that is not mapped at all; probing an anchor must report that instead of
/// faulting. `ReadProcessMemory` is used rather than a raw slice so the probe
/// needs no assumption about the layout of `MEMORY_BASIC_INFORMATION`.
pub(crate) fn read_bytes(address: usize, buffer: &mut [u8]) -> bool {
    let mut read = 0_usize;
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const c_void,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut read,
        )
    };
    ok != 0 && read == buffer.len()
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
    let mut current = [0_u8; 5];
    if !read_bytes(site, &mut current) {
        return Err(format!("site {site:#010X} is not readable"));
    }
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

    let relative = displacement(site, target)?;

    let mut old = 0_u32;
    let ok = unsafe { VirtualProtect(site as *mut c_void, 5, PAGE_EXECUTE_READWRITE, &mut old) };
    if ok == 0 {
        return Err(format!("site {site:#010X} is not writable"));
    }
    let patched = unsafe { core::slice::from_raw_parts_mut(site as *mut u8, 5) };
    // The displacement is stored first and the opcode last: until the opcode
    // lands, the bytes are still the original call, so a thread that runs the
    // site in between never decodes a mismatched instruction. This same-opcode
    // guarantee holds for call sites, where old and new opcode are both `E8`.
    patched[1..5].copy_from_slice(&relative.to_le_bytes());
    patched[0] = OPCODE_CALL_REL32;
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
    let mut current = [0_u8; 5];
    if !read_bytes(address, &mut current) {
        return Err(format!("entry {address:#010X} is not readable"));
    }
    verify_prologue(address, &current, expected)?;

    let relative = displacement(address, target)?;

    let mut old = 0_u32;
    let ok = unsafe { VirtualProtect(address as *mut c_void, 5, PAGE_EXECUTE_READWRITE, &mut old) };
    if ok == 0 {
        return Err(format!("entry {address:#010X} is not writable"));
    }
    let patched = unsafe { core::slice::from_raw_parts_mut(address as *mut u8, 5) };
    // Displacement first, opcode last, so a thread running the prologue while it
    // is patched never sees an `E9` the following bytes do not complete, which
    // would be a wild jump. The intermediate state is not otherwise a valid
    // instruction (a one-byte prologue decodes as its original opcode plus four
    // displacement bytes, and the `mov` of the pack prologue takes the
    // displacement as an operand), so only the absent opcode makes the window
    // safe; it runs during `InitializeASI`, before the front end exists.
    patched[1..5].copy_from_slice(&relative.to_le_bytes());
    patched[0] = OPCODE_JMP_REL32;
    let mut ignored = 0_u32;
    unsafe { VirtualProtect(address as *mut c_void, 5, old, &mut ignored) };

    Ok(())
}

/// Points a six-byte `call dword ptr [slot]` site at `target`.
///
/// The engine calls its renderer through `FF 15 <slot>`: an indirect call that
/// reads the pointer out of the dispatch table. Five bytes of `E8 rel32` plus one
/// `NOP` fill the same six bytes, so the instruction that followed the call still
/// runs: the return address lands on the padding byte, which falls through into
/// it. The engine pushes no arguments at these sites, so no stack layout changes.
///
/// The patch is not undone later. No order of writing the six bytes is safe for
/// a thread that runs the site while it is restored - the half-written form
/// either calls through a partly rewritten slot address or decodes as a wild
/// branch - and the stub it installs is the thing that forwards anyway.
///
/// # Safety
///
/// `site` must point into executable memory of the running game image, and
/// `target` must have the signature of the function the site calls.
pub unsafe fn redirect_slot_call(
    site: usize,
    expected: [u8; 6],
    target: usize,
) -> Result<(), String> {
    let mut current = [0_u8; 6];
    if !read_bytes(site, &mut current) {
        return Err(format!("site {site:#010X} is not readable"));
    }
    if current != expected {
        return Err(format!(
            "site {site:#010X} holds {current:02X?}, expected {expected:02X?}"
        ));
    }

    let relative = displacement(site, target)?;

    let mut old = 0_u32;
    let ok = unsafe { VirtualProtect(site as *mut c_void, 6, PAGE_EXECUTE_READWRITE, &mut old) };
    if ok == 0 {
        return Err(format!("site {site:#010X} is not writable"));
    }
    let patched = unsafe { core::slice::from_raw_parts_mut(site as *mut u8, 6) };
    // Operand and padding first, opcode last. The half-written form is the
    // original `FF 15` reading a partly rewritten slot address, which is not a
    // valid instruction, so the opcode is written last; the window exists only
    // during `InitializeASI`, before the engine has a renderer to call.
    patched[1..5].copy_from_slice(&relative.to_le_bytes());
    patched[5] = OPCODE_NOP;
    patched[0] = OPCODE_CALL_REL32;
    let mut ignored = 0_u32;
    unsafe { VirtualProtect(site as *mut c_void, 6, old, &mut ignored) };

    Ok(())
}

/// Overwrite one complete, verified instruction at a startup-only splice.
#[cfg(target_arch = "x86")]
pub(crate) unsafe fn redirect_projection(site: usize, target: usize) -> Result<(), String> {
    let mut current = [0; 7];
    if !read_bytes(site, &mut current) || current != [0xc7, 0x45, 0xe0, 0x20, 0, 0, 0] {
        return Err("straight-through projection entry does not verify".into());
    }
    let [a, b, c, d] = displacement(site, target)?.to_le_bytes();
    let replacement = [OPCODE_JMP_REL32, a, b, c, d, OPCODE_NOP, OPCODE_NOP];
    let mut old = 0;
    if unsafe { VirtualProtect(site as *mut c_void, 7, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
        return Err("straight-through projection entry is not writable".into());
    }
    unsafe {
        // The executable guard and startup ordering precede all rendering.
        core::ptr::copy_nonoverlapping(replacement.as_ptr(), site as *mut u8, 7);
        let mut ignored = 0;
        VirtualProtect(site as *mut c_void, 7, old, &mut ignored);
        FlushInstructionCache(GetCurrentProcess(), site as *const c_void, 7);
    }
    Ok(())
}

/// Preserve the context push and the three already-stacked DrawIndexed
/// arguments. The wrapper supplies the original slot-12 vtable lookup.
#[cfg(target_arch = "x86")]
pub(crate) unsafe fn redirect_draw_indexed(site: usize, target: usize) -> Result<(), String> {
    let mut current = [0; 6];
    if !read_bytes(site, &mut current) || current != [0x8b, 0x08, 0x50, 0xff, 0x51, 0x30] {
        return Err("DX11 DrawIndexed prelude does not verify".into());
    }
    let [a, b, c, d] = displacement(site + 1, target)?.to_le_bytes();
    let replacement = [0x50, OPCODE_CALL_REL32, a, b, c, d];
    let mut old = 0;
    if unsafe { VirtualProtect(site as *mut c_void, 6, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
        return Err("DX11 DrawIndexed prelude is not writable".into());
    }
    unsafe {
        // Called from the verified driver init gate, before draws begin.
        core::ptr::copy_nonoverlapping(replacement.as_ptr(), site as *mut u8, 6);
        let mut ignored = 0;
        VirtualProtect(site as *mut c_void, 6, old, &mut ignored);
        FlushInstructionCache(GetCurrentProcess(), site as *const c_void, 6);
    }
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

/// Replace the verified seven-byte DXGI call prelude with a call to a
/// stdcall wrapper. The first two pushes are preserved; the wrapper performs
/// the vtable lookup. At this call site EDX is volatile and dead on return.
pub(crate) unsafe fn redirect_present_call(site: usize, target: usize) -> Result<(), String> {
    let mut current = [0; 7];
    if !read_bytes(site, &mut current) || current != [0x8b, 0x11, 0x50, 0x51, 0xff, 0x52, 0x20] {
        return Err("DXGI Present prelude does not verify".to_owned());
    }
    let offset = displacement(site + 2, target)?;
    let [a, b, c, d] = offset.to_le_bytes();
    let replacement = [0x50, 0x51, OPCODE_CALL_REL32, a, b, c, d];
    let mut protect = 0;
    if unsafe {
        VirtualProtect(
            site as *mut c_void,
            replacement.len(),
            PAGE_EXECUTE_READWRITE,
            &mut protect,
        )
    } == 0
    {
        return Err("DXGI Present prelude is not writable".to_owned());
    }
    unsafe {
        // The verified init gate patches this before the renderer draws.
        core::ptr::copy_nonoverlapping(replacement.as_ptr(), site as *mut u8, replacement.len());
        let mut ignored = 0;
        VirtualProtect(
            site as *mut c_void,
            replacement.len(),
            protect,
            &mut ignored,
        );
        FlushInstructionCache(
            GetCurrentProcess(),
            site as *const c_void,
            replacement.len(),
        );
    }
    Ok(())
}

/// Changes a single verified instruction operand in executable memory.
///
/// # Safety
/// The caller must pass a known game instruction that is not executing.
pub(crate) unsafe fn replace_u32(
    address: usize,
    expected: u32,
    replacement: u32,
) -> Result<(), &'static str> {
    let dst = address as *mut u32;
    if !dst.is_aligned() {
        return Err("unaligned initializer operand");
    }
    let len = std::mem::size_of::<u32>();
    let mut old = 0;
    if unsafe { VirtualProtect(dst.cast(), len, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
        return Err("cannot make the game initializer writable");
    }
    let result = if unsafe { dst.read_volatile() } == expected {
        unsafe { dst.write_volatile(replacement) };
        let process = unsafe { GetCurrentProcess() };
        if unsafe { FlushInstructionCache(process, dst.cast(), len) } == 0 {
            unsafe {
                dst.write_volatile(expected);
                FlushInstructionCache(process, dst.cast(), len);
            }
            Err("cannot flush the instruction cache; operand restored")
        } else {
            Ok(())
        }
    } else {
        Err("the size operand changed after verification")
    };
    let mut ignored = 0;
    if unsafe { VirtualProtect(dst.cast(), len, old, &mut ignored) } == 0 {
        crate::log::error("could not restore the initializer page protection");
    }
    result
}
