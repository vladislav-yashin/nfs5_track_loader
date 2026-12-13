//! Import address table patching.
//!
//! The loader never rewrites game code: patching an import thunk is the same
//! mechanism NFS5 Enhanced already uses for `CreateFileA`, and it keeps the
//! patch reversible and detectable at runtime.

use core::ffi::c_void;

const IMAGE_DIRECTORY_ENTRY_EXPORT: usize = 0;
const IMAGE_DIRECTORY_ENTRY_IMPORT: usize = 1;
const IMAGE_ORDINAL_FLAG32: u32 = 0x8000_0000;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
/// `GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT`: resolve, do not take a reference.
const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x0000_0002;
/// `GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS`: the name argument is an address.
const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;

/// `MEMORY_BASIC_INFORMATION`, as `VirtualQuery` fills it.
#[repr(C)]
struct MemoryBasicInformation {
    base_address: *mut c_void,
    allocation_base: *mut c_void,
    allocation_protect: u32,
    region_size: usize,
    state: u32,
    protect: u32,
    memory_type: u32,
}

/// `MEM_COMMIT`.
const MEM_COMMIT: u32 = 0x1000;
/// `PAGE_NOACCESS`.
const PAGE_NOACCESS: u32 = 0x01;
/// `PAGE_GUARD`.
const PAGE_GUARD: u32 = 0x100;

unsafe extern "system" {
    fn VirtualProtect(address: *mut c_void, size: usize, new_protect: u32, old: *mut u32) -> i32;
    fn VirtualQuery(
        address: *const c_void,
        buffer: *mut MemoryBasicInformation,
        length: usize,
    ) -> usize;
    fn GetModuleHandleExA(flags: u32, name: *const c_void, module: *mut *mut c_void) -> i32;
    fn GetModuleFileNameA(module: *mut c_void, buffer: *mut u8, size: u32) -> u32;
}

/// The module that contains `address`, without taking a reference on it.
///
/// This is how a module is identified without observing it being loaded: a
/// pointer the engine itself stores is enough to name the image it lives in.
///
/// # Safety
///
/// Only meaningful in a live process; `address` need not be valid executable
/// code, an unmapped address simply resolves to no module.
#[must_use]
pub unsafe fn module_of(address: usize) -> Option<*mut c_void> {
    if address == 0 {
        return None;
    }
    let mut module: *mut c_void = core::ptr::null_mut();
    let ok = unsafe {
        GetModuleHandleExA(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const c_void,
            &mut module,
        )
    };
    if ok == 0 || module.is_null() {
        None
    } else {
        Some(module)
    }
}

/// The full path of a loaded module, as the operating system reports it.
///
/// # Safety
///
/// `module` must be a handle the operating system gave this process.
#[must_use]
pub unsafe fn module_path(module: *mut c_void) -> Option<String> {
    let mut buffer = [0_u8; 260];
    let written = unsafe { GetModuleFileNameA(module, buffer.as_mut_ptr(), buffer.len() as u32) };
    let written = written as usize;
    if written == 0 || written >= buffer.len() {
        return None;
    }
    Some(String::from_utf8_lossy(&buffer[..written]).into_owned())
}

/// The address a loaded PE32 module exports for `name`, read from its own
/// export directory.
///
/// This is the resolution the engine would get from `GetProcAddress`, obtained
/// without going through the loader, so it works on a module this build never
/// saw load. Every table the walk touches is checked as readable first: a
/// truncated or unexpected image answers `None` instead of faulting.
///
/// The answer is a virtual address - the export's RVA plus `base` - because that
/// is what the engine stores in its dispatch table; see [`crate::pe::Exports`].
///
/// # Safety
///
/// `base` must be the base address of a loaded PE32 image.
#[must_use]
pub unsafe fn export_address(base: usize, name: &str) -> Option<u32> {
    if !is_readable(base, 0x40) {
        return None;
    }
    let reader = unsafe { Pe::new(base) }.ok()?;
    let directory = unsafe { reader.directory(IMAGE_DIRECTORY_ENTRY_EXPORT) }.ok()?;
    if directory == 0 || !is_readable(base + directory, 40) {
        return None;
    }
    let read_u32 = |address: usize| {
        if is_readable(address, 4) {
            Some(unsafe { core::ptr::read_unaligned(address as *const u32) })
        } else {
            None
        }
    };
    let read_string = |address: usize| {
        if !is_readable(address, 1) {
            return None;
        }
        unsafe { reader.c_string(address) }.ok().map(str::to_owned)
    };
    crate::pe::Exports::new(base, directory, &read_u32, &read_string).address(name)
}

/// The imports of a loaded module, one line per imported library.
///
/// Used for diagnosis: when a capture route does not attach, the session log has
/// to say what the module actually imports rather than what it was expected to
/// import. `per_library` bounds the function names listed for each library.
///
/// # Safety
///
/// `module` must be a loaded PE32 image.
#[must_use]
pub unsafe fn import_report(module: *mut c_void, per_library: usize) -> Vec<String> {
    let mut lines = Vec::new();
    if module.is_null() || !is_readable(module as usize, 0x40) {
        return lines;
    }
    let base = module as usize;
    let Ok(reader) = (unsafe { Pe::new(base) }) else {
        return lines;
    };
    let Ok(import_rva) = (unsafe { reader.directory(IMAGE_DIRECTORY_ENTRY_IMPORT) }) else {
        return lines;
    };
    if import_rva == 0 {
        return lines;
    }
    let mut descriptor = base + import_rva;
    while is_readable(descriptor, 20) {
        let name_rva = unsafe { reader.u32(descriptor + 12) };
        let lookup_rva = unsafe { reader.u32(descriptor) };
        let first_thunk = unsafe { reader.u32(descriptor + 16) };
        if name_rva == 0 && first_thunk == 0 {
            break;
        }
        let library = unsafe { reader.c_string(base + name_rva as usize) }
            .unwrap_or("<unreadable>")
            .to_owned();
        let thunks = if lookup_rva != 0 {
            lookup_rva
        } else {
            first_thunk
        } as usize;
        let mut names = Vec::new();
        let mut index = 0_usize;
        while index < 512 {
            let entry = base + thunks + index * 4;
            if !is_readable(entry, 4) {
                break;
            }
            let value = unsafe { reader.u32(entry) };
            if value == 0 {
                break;
            }
            if value & IMAGE_ORDINAL_FLAG32 != 0 {
                names.push(format!("#{}", value & 0xFFFF));
            } else if let Ok(name) = unsafe { reader.c_string(base + value as usize + 2) } {
                names.push(name.to_owned());
            }
            index += 1;
        }
        let shown = names.len().min(per_library);
        lines.push(format!(
            "{library}: {} entr(ies): {}{}",
            names.len(),
            names[..shown].join(", "),
            if names.len() > shown { ", ..." } else { "" }
        ));
        descriptor += 20;
    }
    lines
}

fn query_memory(address: usize) -> Option<MemoryBasicInformation> {
    let mut information = MemoryBasicInformation {
        base_address: core::ptr::null_mut(),
        allocation_base: core::ptr::null_mut(),
        allocation_protect: 0,
        region_size: 0,
        state: 0,
        protect: 0,
        memory_type: 0,
    };
    let asked = unsafe {
        VirtualQuery(
            address as *const c_void,
            &mut information,
            core::mem::size_of::<MemoryBasicInformation>(),
        )
    };
    (asked == core::mem::size_of::<MemoryBasicInformation>()).then_some(information)
}

/// Diagnostic allocation identity, not proof of file identity or lifetime.
pub(crate) fn allocation_info(address: usize) -> Option<(usize, u32)> {
    let info = query_memory(address)?;
    (info.state == MEM_COMMIT).then_some((info.allocation_base as usize, info.memory_type))
}
/// `true` when `length` bytes at `address` are committed and readable.
///
/// Used before reading a buffer the engine only names by an argument, where a
/// wrong guess would not corrupt a picture but take the game down.
#[must_use]
pub fn is_readable(address: usize, length: usize) -> bool {
    let Some(information) = query_memory(address) else {
        return false;
    };
    if information.state != MEM_COMMIT {
        return false;
    }
    if information.protect & (PAGE_NOACCESS | PAGE_GUARD) != 0 {
        return false;
    }
    let end = information.base_address as usize + information.region_size;
    end >= address.saturating_add(length)
}

/// One import thunk that was replaced.
///
/// Hooks live for the process lifetime: the ASI is never unloaded, and the
/// loader refuses to patch an unsupported executable instead of unpatching later.
#[derive(Debug, Clone, Copy)]
pub struct Slot {
    original: usize,
}

impl Slot {
    /// The function that was installed before the hook.
    #[must_use]
    pub fn original(&self) -> usize {
        self.original
    }
}

/// Replaces one imported function in the import table of `module`.
///
/// `module_name` is compared case-insensitively, exactly as it appears in the
/// import descriptor (`KERNEL32.dll`).
///
/// # Safety
///
/// `module` must be a loaded PE32 image and `replacement` must have the exact
/// signature of the imported function.
pub unsafe fn hook_import(
    module: *mut c_void,
    module_name: &str,
    function: &str,
    replacement: *mut c_void,
) -> Result<Slot, String> {
    if module.is_null() {
        return Err("module handle is null".into());
    }
    let base = module as usize;
    let reader = unsafe { Pe::new(base)? };

    let import_rva = unsafe { reader.directory(IMAGE_DIRECTORY_ENTRY_IMPORT) }?;
    if import_rva == 0 {
        return Err("the image has no import directory".into());
    }

    let mut descriptor = base + import_rva;
    loop {
        let name_rva = unsafe { reader.u32(descriptor + 12) };
        let lookup_rva = unsafe { reader.u32(descriptor) };
        let first_thunk = unsafe { reader.u32(descriptor + 16) };
        if name_rva == 0 && first_thunk == 0 {
            break;
        }
        let library = unsafe { reader.c_string(base + name_rva as usize)? };
        if library.eq_ignore_ascii_case(module_name) {
            if lookup_rva == 0 {
                return Err(format!(
                    "'{library}' has no import lookup table, its imports cannot be hooked"
                ));
            }
            // The loader overwrites the first-thunk array with resolved addresses,
            // so the names are only readable through the lookup table. The
            // replacement goes into the matching first-thunk slot.
            let lookup = base + lookup_rva as usize;
            let slot = base + first_thunk as usize;
            let mut index = 0_usize;
            loop {
                let value = unsafe { reader.u32(lookup + index * 4) };
                if value == 0 {
                    break;
                }
                if value & IMAGE_ORDINAL_FLAG32 == 0 {
                    let name = unsafe { reader.c_string(base + value as usize + 2)? };
                    if name == function {
                        let original = unsafe { reader.u32(slot + index * 4) } as usize;
                        unsafe {
                            write_slot((slot + index * 4) as *mut u32, replacement as usize)?
                        };
                        return Ok(Slot { original });
                    }
                }
                index += 1;
            }
            return Err(format!(
                "the import table of '{library}' has no '{function}' entry"
            ));
        }
        descriptor += 20;
    }
    Err(format!("'{module_name}' is not imported"))
}

pub(crate) unsafe fn write_slot(slot: *mut u32, value: usize) -> Result<(), String> {
    let mut old = 0_u32;
    let ok = unsafe { VirtualProtect(slot as *mut c_void, 4, PAGE_EXECUTE_READWRITE, &mut old) };
    if ok == 0 {
        return Err("cannot make the import thunk writable".into());
    }
    unsafe { core::ptr::write_volatile(slot, value as u32) };
    let mut ignored = 0_u32;
    unsafe { VirtualProtect(slot as *mut c_void, 4, old, &mut ignored) };
    Ok(())
}

/// Minimal PE32 reader for the fields the loader needs.
struct Pe {
    base: usize,
    optional: usize,
}

impl Pe {
    unsafe fn new(base: usize) -> Result<Self, String> {
        if unsafe { core::ptr::read_unaligned((base + 0x3C) as *const u32) } as usize > 0x1000 {
            return Err("implausible DOS header".into());
        }
        let lfanew = unsafe { core::ptr::read_unaligned((base + 0x3C) as *const u32) } as usize;
        let signature = unsafe { core::ptr::read_unaligned((base + lfanew) as *const u32) };
        if signature != 0x0000_4550 {
            return Err("missing PE signature".into());
        }
        let optional = base + lfanew + 24;
        let magic = unsafe { core::ptr::read_unaligned(optional as *const u16) };
        if magic != 0x010B {
            return Err(format!("not a PE32 image (magic {magic:#06X})"));
        }
        Ok(Self { base, optional })
    }

    unsafe fn u32(&self, address: usize) -> u32 {
        unsafe { core::ptr::read_unaligned(address as *const u32) }
    }

    unsafe fn directory(&self, index: usize) -> Result<usize, String> {
        let count = unsafe { core::ptr::read_unaligned((self.optional + 92) as *const u32) };
        if index as u32 >= count {
            return Err(format!("the image has no data directory {index}"));
        }
        Ok(unsafe { self.u32(self.optional + 96 + index * 8) } as usize)
    }

    unsafe fn c_string(&self, address: usize) -> Result<&'static str, String> {
        let mut length = 0_usize;
        while length < 256 {
            let byte = unsafe { core::ptr::read_unaligned((address + length) as *const u8) };
            if byte == 0 {
                break;
            }
            length += 1;
        }
        if length == 256 {
            return Err("unterminated import name".into());
        }
        let bytes = unsafe { core::slice::from_raw_parts(address as *const u8, length) };
        core::str::from_utf8(bytes).map_err(|_| "non-UTF-8 import name".to_owned())
    }

    #[allow(dead_code)]
    fn base(&self) -> usize {
        self.base
    }
}
