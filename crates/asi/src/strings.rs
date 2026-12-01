//! Front-end display names.
//!
//! The circuit list does not show the name stored in the catalogue record: the
//! front end takes the record's `+0x04` id and resolves it through the loaded
//! locale packs. A package can therefore only be named by answering that lookup.
//!
//! Two entry points cover the front end:
//!
//! * `0x004E06D0` is the global by-id lookup over the packs at `0x00690714`; the
//!   circuit-list name method reaches it at `0x004FB28B`;
//! * `0x00508CB0` is the `festrings` pack lookup, which shares the same id space
//!   and is called from `0x00508F4A`.
//!
//! Both take one dword id, return a `char *` in EAX and let the caller pop the
//! argument (cdecl; see the calling-convention note below). Each is redirected
//! with a five-byte jump over its prologue to a stub that answers the reserved
//! ids with loader-owned strings and otherwise re-runs the displaced
//! instructions before resuming the original body. No locale file and no engine
//! string is touched, and an id the loader does not know returns exactly what the
//! engine returned before.

use core::ffi::c_void;
use std::ffi::CString;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{LabelRegistration, log, patch};

/// Link-time addresses of the redirected lookups.
mod link {
    /// Global by-id lookup over the loaded locale packs.
    pub const LOOKUP_GLOBAL: usize = 0x004E_06D0;
    /// First instruction after the prologue of [`LOOKUP_GLOBAL`].
    pub const RESUME_GLOBAL: usize = 0x004E_06D5;
    /// `festrings` pack lookup.
    pub const LOOKUP_PACK: usize = 0x0050_8CB0;
    /// First instruction after the prologue of [`LOOKUP_PACK`].
    pub const RESUME_PACK: usize = 0x0050_8CB5;
    /// `DAT_00699D58`: the loaded `festrings` pack that [`LOOKUP_PACK`] reads.
    pub const FESTRINGS_PACK: usize = 0x0069_9D58;
}

/// Verified prologue of [`link::LOOKUP_GLOBAL`]: `push ebx; mov ebx, [esp + 8]`.
const PROLOGUE_GLOBAL: [u8; 5] = [0x53, 0x8B, 0x5C, 0x24, 0x08];
/// Verified prologue of [`link::LOOKUP_PACK`]: `mov eax, [0x00699D58]`.
const PROLOGUE_PACK: [u8; 5] = [0xA1, 0x58, 0x9D, 0x69, 0x00];

// Calling convention, both entry points: cdecl with one dword id, `char *` in
// EAX, and the caller pops the argument, so the stubs answer with a bare `ret`.
// Evidence from the recorded disassembly listing of the verified build
// (`.local/references/upstream/prsche-disasm/research/v2/binaries/
// Porsche.exe-ddd748fdbe6d/disassembly.asm`):
//
// * `0x004E06D0` returns through `c3 RET` at `0x004E06E3` and `0x004E0745` (no
//   `ret imm16`), and its caller at `0x004B877C` follows the call with
//   `83C404 ADD ESP,0x4`.
// * `0x00508CB0` returns through `c3 RET` at `0x00508CBE` and `0x00508CCD`, and
//   its caller at `0x00508F4A` follows the call with `83C404 ADD ESP,0x4`.
// * NFS5 Enhanced binds the same entry point as
//   `const char *(__cdecl *)(int)` (`parts_catalog.cpp`, `localize`).
//
// The exported `prototypes.h` note of the same corpus says `__stdcall`; that is
// Ghidra's default inference and the bytes above contradict it.

static BASE: AtomicUsize = AtomicUsize::new(0);
static RESUME_GLOBAL: AtomicUsize = AtomicUsize::new(0);
static RESUME_PACK: AtomicUsize = AtomicUsize::new(0);

/// The registered label ids and the strings they resolve to.
///
/// The strings are owned here for the process lifetime, so a pointer the engine
/// received from the lookup stays valid for as long as it may keep it.
#[derive(Default)]
struct Registry {
    names: Vec<CString>,
    entries: Vec<(u32, usize)>,
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();

/// Installed redirects, kept for the startup log.
#[derive(Debug, Default)]
pub struct Installed {
    pub global: bool,
    pub pack: bool,
}

fn at(link_address: usize) -> usize {
    let base = BASE.load(Ordering::SeqCst);
    base.wrapping_add(link_address.wrapping_sub(0x0040_0000))
}

// Both stubs run at the function entry, so the stack still holds only the return
// address and the id, which sits at `[esp + 4]` and at `[esp + 12]` after the two
// saved registers. Neither stub touches a callee-saved register on the answered
// path; the miss path re-runs the displaced instructions and jumps back.
core::arch::global_asm!(
    ".text",
    ".globl _nfs5_string_lookup_global",
    "_nfs5_string_lookup_global:",
    "push ecx",
    "push edx",
    "push dword ptr [esp + 12]",
    "call {resolve}",
    "add esp, 4",
    "pop edx",
    "pop ecx",
    "test eax, eax",
    "jz 1f",
    "ret",
    "1:",
    "push ebx",
    "mov ebx, dword ptr [esp + 8]",
    "jmp dword ptr [{resume}]",
    resolve = sym resolve,
    resume = sym RESUME_GLOBAL,
);

core::arch::global_asm!(
    ".text",
    ".globl _nfs5_string_lookup_pack",
    "_nfs5_string_lookup_pack:",
    "push ecx",
    "push edx",
    "push dword ptr [esp + 12]",
    "call {resolve}",
    "add esp, 4",
    "pop edx",
    "pop ecx",
    "test eax, eax",
    "jz 1f",
    "ret",
    "1:",
    "call {pack}",
    "jmp dword ptr [{resume}]",
    resolve = sym resolve,
    pack = sym festrings_pack,
    resume = sym RESUME_PACK,
);

unsafe extern "C" {
    fn nfs5_string_lookup_global();
    fn nfs5_string_lookup_pack();
}

/// Answers a reserved label id from the registry.
///
/// Runs on the game's own thread and only reads a process-lifetime table, so it
/// cannot block, allocate or unwind.
extern "C" fn resolve(id: u32) -> *const u8 {
    let Some(registry) = REGISTRY.get() else {
        return core::ptr::null();
    };
    for (entry_id, pointer) in &registry.entries {
        if *entry_id == id {
            return *pointer as *const u8;
        }
    }
    core::ptr::null()
}

/// Reads the loaded `festrings` pack for the redirected prologue.
extern "C" fn festrings_pack() -> *const u8 {
    unsafe { patch::read_u32(at(link::FESTRINGS_PACK)) as *const u8 }
}

/// Registers the package labels and redirects the two by-id lookups.
///
/// A prologue that does not match the verified bytes is reported and left alone:
/// the built-in fallback label stays in place and no other circuit's name is
/// shown.
///
/// # Safety
///
/// Must run once, in the game process, after the module base is known.
pub unsafe fn install(module: *mut c_void, labels: Vec<LabelRegistration>) -> Installed {
    let mut installed = Installed::default();
    if labels.is_empty() {
        log::info("no package display names to register");
        return installed;
    }

    // The registry owns the strings and lives for the process lifetime, so the
    // pointers it hands out stay valid for as long as the engine may keep them.
    let mut registry = Registry::default();
    for label in labels {
        for id in [label.title, label.selector] {
            log::info(format!(
                "front-end label {id} -> '{}'",
                label.name.to_string_lossy()
            ));
            registry
                .entries
                .push((u32::from(id), label.name.as_ptr() as usize));
        }
        registry.names.push(label.name);
    }
    if REGISTRY.set(registry).is_err() {
        log::error("the front-end label registry is already installed; no id was added");
        return installed;
    }

    BASE.store(module as usize, Ordering::SeqCst);
    RESUME_GLOBAL.store(at(link::RESUME_GLOBAL), Ordering::SeqCst);
    RESUME_PACK.store(at(link::RESUME_PACK), Ordering::SeqCst);

    match unsafe {
        patch::redirect_entry(
            at(link::LOOKUP_GLOBAL),
            &PROLOGUE_GLOBAL,
            nfs5_string_lookup_global as *const () as usize,
        )
    } {
        Ok(()) => installed.global = true,
        Err(error) => log::error(format!("circuit-list names are unavailable: {error}")),
    }
    match unsafe {
        patch::redirect_entry(
            at(link::LOOKUP_PACK),
            &PROLOGUE_PACK,
            nfs5_string_lookup_pack as *const () as usize,
        )
    } {
        Ok(()) => installed.pack = true,
        Err(error) => log::error(format!("circuit-selector names are unavailable: {error}")),
    }

    installed
}
