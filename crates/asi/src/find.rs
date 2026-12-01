//! Track-directory enumeration.
//!
//! The engine lists `GameData\Track\*.crp` and keeps only catalogue records whose
//! resource stem appears in that listing, so a package has to be visible there
//! even though its files live in `CustomTracks\`. The layer delegates to the real
//! `FindFirstFileA`/`FindNextFileA` and appends the package entries after the
//! installation's own results; nothing is hidden or reordered.

use core::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::log;

/// `WIN32_FIND_DATAA` is 320 bytes on 32-bit Windows.
const FIND_DATA_SIZE: usize = 320;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const ERROR_NO_MORE_FILES: u32 = 18;
const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

type FindFirstFileAFn = unsafe extern "system" fn(*const u8, *mut c_void) -> *mut c_void;
type FindNextFileAFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type FindCloseFn = unsafe extern "system" fn(*mut c_void) -> i32;
type SetLastErrorFn = unsafe extern "system" fn(u32);

static ORIGINAL_FIND_FIRST: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_FIND_NEXT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_FIND_CLOSE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_LAST_ERROR: AtomicUsize = AtomicUsize::new(0);

/// Synthetic handles start above the range the real API hands out.
const SYNTHETIC_BASE: usize = 0x4E46_0000;

struct Pending {
    handle: usize,
    synthetic_handle: bool,
    entries: Vec<(String, u32)>,
    next: usize,
}

static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
static NEXT_SYNTHETIC: AtomicUsize = AtomicUsize::new(0);

/// Records the resolved imports so the hooks can delegate.
pub(crate) fn store(first: usize, next: usize, close: usize, set_last_error: usize) {
    ORIGINAL_FIND_FIRST.store(first, Ordering::SeqCst);
    ORIGINAL_FIND_NEXT.store(next, Ordering::SeqCst);
    ORIGINAL_FIND_CLOSE.store(close, Ordering::SeqCst);
    ORIGINAL_SET_LAST_ERROR.store(set_last_error, Ordering::SeqCst);
}

fn with_pending<R>(body: impl FnOnce(&mut Vec<Pending>) -> R) -> R {
    let mut pending = match PENDING.lock() {
        Ok(pending) => pending,
        Err(poisoned) => poisoned.into_inner(),
    };
    body(&mut pending)
}

/// `true` when the pattern asks for circuit resources in the track directory.
#[must_use]
pub fn is_track_scan(pattern: &str) -> bool {
    let folded = pattern.replace('/', "\\").to_ascii_lowercase();
    folded.contains("gamedata\\track\\") && folded.ends_with("*.crp")
}

/// Writes one entry into a caller-provided `WIN32_FIND_DATAA`.
///
/// # Safety
///
/// `data` must point to at least [`FIND_DATA_SIZE`] writable bytes.
pub unsafe fn write_entry(data: *mut c_void, name: &str, size: u32) {
    let base = data.cast::<u8>();
    unsafe { core::ptr::write_bytes(base, 0, FIND_DATA_SIZE) };
    unsafe { core::ptr::write_unaligned(base as *mut u32, FILE_ATTRIBUTE_NORMAL) };
    unsafe { core::ptr::write_unaligned(base.add(32) as *mut u32, size) };
    let bytes = name.as_bytes();
    let count = bytes.len().min(259);
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), base.add(44), count) };
}

/// Registers the package entries for an enumeration handle.
///
/// Returns the synthetic handle when the installation has no circuit at all, so
/// the caller returns it instead of `INVALID_HANDLE_VALUE`.
pub(crate) fn begin(
    handle: *mut c_void,
    entries: &[(String, u32)],
    data: *mut c_void,
) -> Option<*mut c_void> {
    if handle != INVALID_HANDLE_VALUE {
        with_pending(|pending| {
            pending.push(Pending {
                handle: handle as usize,
                synthetic_handle: false,
                entries: entries.to_vec(),
                next: 0,
            });
        });
        log::trace(format!(
            "find     track scan appended {} package entry/entries",
            entries.len()
        ));
        return None;
    }

    let index = NEXT_SYNTHETIC.fetch_add(1, Ordering::SeqCst);
    let synthetic = (SYNTHETIC_BASE + index) as *mut c_void;
    with_pending(|pending| {
        pending.push(Pending {
            handle: synthetic as usize,
            synthetic_handle: true,
            entries: entries.to_vec(),
            next: 1,
        });
    });
    if let Some((name, size)) = entries.first() {
        unsafe { write_entry(data, name, *size) };
    }
    log::trace(format!(
        "find     track scan served synthetically ({} entry/entries)",
        entries.len()
    ));
    Some(synthetic)
}

/// Serves the next package entry for a handle, after the installation's own.
pub(crate) fn next(handle: *mut c_void, data: *mut c_void) -> bool {
    let entry = with_pending(|pending| {
        let entry = pending
            .iter_mut()
            .find(|entry| entry.handle == handle as usize)?;
        let (name, size) = entry.entries.get(entry.next)?.clone();
        entry.next += 1;
        Some((name, size))
    });
    match entry {
        Some((name, size)) => {
            unsafe { write_entry(data, &name, size) };
            true
        }
        None => false,
    }
}

/// Releases the state of a handle and reports whether it was ours.
pub(crate) fn close(handle: *mut c_void) -> bool {
    with_pending(|pending| {
        let index = pending
            .iter()
            .position(|entry| entry.handle == handle as usize);
        index
            .map(|index| pending.remove(index).synthetic_handle)
            .unwrap_or(false)
    })
}

/// Reports the end of an enumeration through the original error setter.
fn no_more_files() {
    let address = ORIGINAL_SET_LAST_ERROR.load(Ordering::SeqCst);
    if address == 0 {
        return;
    }
    let set_last_error: SetLastErrorFn = unsafe { core::mem::transmute(address) };
    unsafe { set_last_error(ERROR_NO_MORE_FILES) };
}

/// `FindFirstFileA` body, shared with the hook.
///
/// # Safety
///
/// The arguments must be the ones the API received.
pub unsafe fn find_first(
    pattern: *const u8,
    data: *mut c_void,
    entries: &[(String, u32)],
) -> *mut c_void {
    let original: FindFirstFileAFn =
        unsafe { core::mem::transmute(ORIGINAL_FIND_FIRST.load(Ordering::SeqCst)) };
    let handle = unsafe { original(pattern, data) };
    if entries.is_empty() || pattern.is_null() || data.is_null() {
        return handle;
    }
    let requested = unsafe { read_c_string(pattern) };
    if !is_track_scan(&requested) {
        return handle;
    }
    match begin(handle, entries, data) {
        Some(synthetic) => synthetic,
        None => handle,
    }
}

/// `true` when the handle was invented by this layer and must not reach the API.
fn is_synthetic(handle: *mut c_void) -> bool {
    with_pending(|pending| {
        pending
            .iter()
            .any(|entry| entry.handle == handle as usize && entry.synthetic_handle)
    })
}

/// `FindNextFileA` body: real entries first, package entries last.
///
/// # Safety
///
/// The arguments must be the ones the API received.
pub unsafe fn find_next(handle: *mut c_void, data: *mut c_void) -> i32 {
    if !is_synthetic(handle) {
        let original: FindNextFileAFn =
            unsafe { core::mem::transmute(ORIGINAL_FIND_NEXT.load(Ordering::SeqCst)) };
        let result = unsafe { original(handle, data) };
        if result != 0 {
            return result;
        }
    }
    if next(handle, data) {
        return 1;
    }
    no_more_files();
    0
}

/// `FindClose` body.
///
/// # Safety
///
/// The handle must come from `FindFirstFileA`.
pub unsafe fn find_close(handle: *mut c_void) -> i32 {
    if close(handle) {
        return 1;
    }
    let original: FindCloseFn =
        unsafe { core::mem::transmute(ORIGINAL_FIND_CLOSE.load(Ordering::SeqCst)) };
    unsafe { original(handle) }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_track_scan_pattern() {
        assert!(is_track_scan(".\\gamedata\\track\\*.crp"));
        assert!(is_track_scan("v:\\.\\GAMEDATA\\TRACK\\*.CRP"));
        assert!(!is_track_scan(".\\gamedata\\track\\*.scn"));
        assert!(!is_track_scan(".\\gamedata\\cars\\*.crp"));
    }
}
