//! Record injection.
//!
//! Two call sites are redirected:
//!
//! * after `FUN_004fae20` loads the catalogue, the loader appends one
//!   record per missing package to the table at `0x00691CE8` so results and lookups can
//!   resolve the circuit;
//! * before `FUN_004fbc10` builds the front-end rows, the loader appends all package
//!   records to the filtered vector at `0x00691D00` so the circuit is listed.
//!
//! Records are allocated with the game's own allocators and pushed with the game's
//! own vector helper, so the engine frees them exactly as it frees its own.

use core::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use nfs5_custom_tracks_core::{
    RECORD_STRIDE, missing_catalogue_records, refresh_catalogue_track_types,
};

use crate::log;
use crate::patch;

/// Link-time addresses of the injected code and data.
mod link {
    pub const CATALOGUE_LOAD: usize = 0x004F_AE20;
    pub const BUILD_ROWS: usize = 0x004F_BC10;
    pub const CATALOGUE_POINTER: usize = 0x0069_1C90;
    pub const CATALOGUE_COUNT: usize = 0x0069_1C94;
    pub const CATALOGUE_TABLE: usize = 0x0069_1CE8;
    pub const FILTERED_VECTOR: usize = 0x0069_1D00;
    pub const ALLOC_BLOCK: usize = 0x0059_ECB0;
    /// Two-argument allocation wrapper; used by the engine for row records.
    pub const ALLOC_RECORD: usize = 0x0059_EFC0;
    pub const FLAGS_GETTER: usize = 0x004E_0780;
    pub const VECTOR_INSERT: usize = 0x0047_FB80;
    pub const TRACKS_TAG: usize = 0x005D_B338;
    /// `call FUN_004fae20` in the front-end initializer.
    pub const SITE_CATALOGUE_LOAD: usize = 0x004D_36BE;
    /// `call FUN_004fbc10` at the end of `FUN_004fb750`.
    pub const SITE_BUILD_ROWS: usize = 0x004F_BA67;
}

type AllocBlockFn = unsafe extern "C" fn(u32, u32, *const u8) -> *mut u8;
type AllocRecordFn = unsafe extern "C" fn(u32, u32) -> *mut u8;
type FlagsFn = unsafe extern "C" fn(u32) -> u32;
type CatalogueLoadFn = unsafe extern "C" fn();
type BuildRowsFn = unsafe extern "C" fn();

// The thiscall insert helper takes its vector in ECX and pops its two stack
// arguments itself, so the trampoline must not adjust the stack after the call.
core::arch::global_asm!(
    ".text",
    ".globl _nfs5_insert_pointer",
    "_nfs5_insert_pointer:",
    "push ebp",
    "mov ebp, esp",
    "mov eax, [ebp + 8]",
    "mov ecx, [ebp + 12]",
    "push dword ptr [ebp + 20]",
    "push dword ptr [ebp + 16]",
    "call eax",
    "pop ebp",
    "ret",
);

unsafe extern "C" {
    fn nfs5_insert_pointer(
        target: *mut c_void,
        vector: *mut c_void,
        pos: *mut c_void,
        value: *mut c_void,
    );
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static RECORDS: OnceLock<Vec<Vec<u8>>> = OnceLock::new();

fn at(link_address: usize) -> usize {
    let base = BASE.load(Ordering::SeqCst);
    base.wrapping_add(link_address.wrapping_sub(0x0040_0000))
}

fn records() -> &'static [Vec<u8>] {
    RECORDS.get().map(Vec::as_slice).unwrap_or(&[])
}

/// Installs the two call-site hooks and prepares the records.
///
/// # Safety
///
/// Must run once, in the game process, after the module base is known.
pub unsafe fn install(module: *mut c_void, prepared: Vec<Vec<u8>>) -> Result<(), String> {
    BASE.store(module as usize, Ordering::SeqCst);
    let _ = RECORDS.set(prepared);
    if records().is_empty() {
        log::info("no catalogue records to inject");
        return Ok(());
    }

    unsafe {
        let catalogue = patch::redirect(
            at(link::SITE_CATALOGUE_LOAD),
            at(link::CATALOGUE_LOAD),
            after_catalogue_load as *const () as usize,
        )?;
        let rows = patch::redirect(
            at(link::SITE_BUILD_ROWS),
            at(link::BUILD_ROWS),
            before_build_rows as *const () as usize,
        )?;
        log::info(format!(
            "call sites patched: {:#010X} (was {:#010X}) and {:#010X} (was {:#010X})",
            catalogue.site, catalogue.original_target, rows.site, rows.original_target
        ));
    }
    log::info(format!(
        "catalogue injection installed for {} record(s)",
        records().len()
    ));
    Ok(())
}

/// Runs after the installation catalogue was parsed.
unsafe extern "C" fn after_catalogue_load() {
    let original: CatalogueLoadFn = unsafe { core::mem::transmute(at(link::CATALOGUE_LOAD)) };
    unsafe { original() };
    let _ = std::panic::catch_unwind(|| unsafe { append_to_catalogue() });
}

/// Runs before the front-end rows are built.
unsafe extern "C" fn before_build_rows() {
    let _ = std::panic::catch_unwind(|| unsafe { append_to_rows() });
    let original: BuildRowsFn = unsafe { core::mem::transmute(at(link::BUILD_ROWS)) };
    unsafe { original() };
}

unsafe fn append_to_catalogue() {
    let count = unsafe { patch::read_u32(at(link::CATALOGUE_COUNT)) } as usize;
    let table = unsafe { patch::read_u32(at(link::CATALOGUE_TABLE)) } as usize;
    if table == 0 || count == 0 {
        log::warn("catalogue table is empty; records not injected");
        return;
    }

    if count > (isize::MAX as usize / RECORD_STRIDE).saturating_sub(records().len()) {
        log::error("catalogue exceeds the addressable size");
        return;
    }
    let loaded = unsafe { core::slice::from_raw_parts(table as *const u8, count * RECORD_STRIDE) };
    let missing = missing_catalogue_records(loaded, records());
    let pending = missing.len();
    let size = (count + pending) * RECORD_STRIDE;
    let alloc: AllocBlockFn = unsafe { core::mem::transmute(at(link::ALLOC_BLOCK)) };
    let block = unsafe { alloc(size as u32, 0, at(link::TRACKS_TAG) as *const u8) };
    if block.is_null() {
        log::error("cannot allocate the extended catalogue");
        return;
    }

    unsafe { core::ptr::copy_nonoverlapping(loaded.as_ptr(), block, loaded.len()) };
    let loaded_records = unsafe { core::slice::from_raw_parts_mut(block, loaded.len()) };
    let updated = refresh_catalogue_track_types(loaded_records, records());
    if updated != 0 {
        log::info(format!(
            "track type refreshed in {updated} saved catalogue record(s)"
        ));
    }
    let mut offset = loaded.len();
    for record in missing {
        unsafe { core::ptr::copy_nonoverlapping(record.as_ptr(), block.add(offset), record.len()) };
        offset += RECORD_STRIDE;
    }

    unsafe {
        // The previous block stays allocated: live references may still point into
        // it, and the shutdown path frees the pointer that is current then.
        patch::write_u32(at(link::CATALOGUE_POINTER), block as u32);
        patch::write_u32(at(link::CATALOGUE_TABLE), block as u32);
        patch::write_u32(at(link::CATALOGUE_COUNT), (count + pending) as u32);
    }
    log::info(format!(
        "catalogue extended: {count} loaded + {pending} new package record(s)"
    ));
}

unsafe fn append_to_rows() {
    // `0x00691D00` holds a pointer to the vector object, not the vector itself.
    let vector = unsafe { patch::read_u32(at(link::FILTERED_VECTOR)) };
    if vector == 0 {
        log::warn("the circuit list vector is not allocated; records not injected");
        return;
    }
    let pending = records().len();
    // The engine allocates every row record through the two-argument wrapper
    // `FUN_0059efc0(0x4A8, FUN_004e0780(1))` (see `0x4FB942`), so the same pair
    // is used here; freeing goes through the shared memory-manager vtable.
    let alloc: AllocRecordFn = unsafe { core::mem::transmute(at(link::ALLOC_RECORD)) };
    let flags_of: FlagsFn = unsafe { core::mem::transmute(at(link::FLAGS_GETTER)) };
    let target = at(link::VECTOR_INSERT) as *mut c_void;
    let flags = unsafe { flags_of(1) };
    log::trace(format!(
        "rows: vector at {vector:#010X}, flags {flags:#010X}"
    ));

    for record in records() {
        let block = unsafe { alloc(record.len() as u32, flags) };
        if block.is_null() {
            log::error("cannot allocate a catalogue record for the circuit list");
            return;
        }
        unsafe { core::ptr::copy_nonoverlapping(record.as_ptr(), block, record.len()) };
        // `FUN_0047fb80(this, pos, value_ptr)` receives the value BY POINTER:
        // it stores `*value_ptr` into the slot at `pos` (`mov (%edx),%edi` at
        // `0x47FBA9`), and the game passes the address of a stack local. The
        // record pointer therefore sits in a local whose address is forwarded.
        let end = unsafe { patch::read_u32(vector as usize + 4) } as *mut c_void;
        let mut slot: *mut u8 = block;
        unsafe {
            nfs5_insert_pointer(
                target,
                vector as *mut c_void,
                end,
                core::ptr::addr_of_mut!(slot) as *mut c_void,
            );
        }

        // The engine must see the record we just pushed; anything else means the
        // allocator or the insert returned something unexpected.
        let begin = unsafe { patch::read_u32(vector as usize) } as usize;
        let end = unsafe { patch::read_u32(vector as usize + 4) } as usize;
        let count = end.saturating_sub(begin) / 4;
        if begin == 0 || end < begin || count == 0 || count > 1024 {
            log::error(format!(
                "circuit list state is implausible after the insert: begin {begin:#010X}, end {end:#010X}"
            ));
            return;
        }
        let stored = unsafe { patch::read_u32(begin + (count - 1) * 4) } as usize;
        if stored != block as usize {
            log::error(format!(
                "circuit list insert did not store the record (expected {block:p}, found {stored:#010X})"
            ));
            return;
        }
    }
    log::info(format!(
        "{pending} package record(s) added to the circuit list"
    ));
}
