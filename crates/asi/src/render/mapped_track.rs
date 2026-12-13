//! Observe the native mapping lifetime for package geometry, never alter it.

use core::ffi::c_void;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::{iat, log};

type Handle = *mut c_void;
type CreateMapping =
    unsafe extern "system" fn(Handle, *mut c_void, u32, u32, u32, *const u8) -> Handle;
type MapView = unsafe extern "system" fn(Handle, u32, u32, u32, usize) -> *mut c_void;
type UnmapView = unsafe extern "system" fn(*const c_void) -> i32;
type Close = unsafe extern "system" fn(Handle) -> i32;

unsafe extern "system" {
    fn GetFileSizeEx(handle: Handle, len: *mut i64) -> i32;
    fn GetLastError() -> u32;
    fn SetLastError(error: u32);
}

const MEM_MAPPED: u32 = 0x40000;
const LIMIT: usize = 32;
static ENABLED: AtomicBool = AtomicBool::new(false);
static CREATE: AtomicUsize = AtomicUsize::new(0);
static MAP: AtomicUsize = AtomicUsize::new(0);
static UNMAP: AtomicUsize = AtomicUsize::new(0);
static CLOSE: AtomicUsize = AtomicUsize::new(0);
static STATE: Mutex<Mappings> = Mutex::new(Mappings::new());

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Resource {
    ticket: u64,
    length: usize,
}

#[derive(Clone, Copy)]
struct View {
    resource: Resource,
    generation: u64,
}

impl View {
    fn offset(self, base: usize, address: usize, len: usize) -> Option<usize> {
        let offset = address.checked_sub(base)?;
        (len != 0 && offset.checked_add(len)? <= self.resource.length).then_some(offset)
    }
}

struct Mappings {
    current_id: Option<String>,
    generation: u64,
    next_ticket: u64,
    files: BTreeMap<usize, Resource>,
    objects: BTreeMap<usize, Resource>,
    views: BTreeMap<usize, View>,
}

impl Mappings {
    const fn new() -> Self {
        Self {
            current_id: None,
            generation: 0,
            next_ticket: 0,
            files: BTreeMap::new(),
            objects: BTreeMap::new(),
            views: BTreeMap::new(),
        }
    }

    fn reset(&mut self, id: Option<&str>) {
        self.current_id = id.map(str::to_owned);
        self.generation = self.generation.wrapping_add(1);
        self.files.clear();
        self.objects.clear();
        self.views.clear();
    }

    fn open(&mut self, handle: usize, id: &str, length: usize) {
        if self.current_id.as_deref() != Some(id) {
            self.reset(Some(id));
        }
        // If a close slipped past observation, do not keep the old handle.
        self.close(handle);
        if handle == 0 || length == 0 || self.files.len() >= LIMIT {
            return;
        }
        self.next_ticket = self.next_ticket.wrapping_add(1);
        self.files.insert(
            handle,
            Resource {
                ticket: self.next_ticket,
                length,
            },
        );
    }

    fn create(&mut self, file: usize, expected: Resource, object: usize) -> bool {
        if self.files.get(&file) != Some(&expected) || object == 0 {
            return false;
        }
        self.close(object);
        if self.objects.len() >= LIMIT {
            return false;
        }
        self.next_ticket = self.next_ticket.wrapping_add(1);
        self.objects.insert(
            object,
            Resource {
                ticket: self.next_ticket,
                length: expected.length,
            },
        );
        true
    }

    fn map(
        &mut self,
        object: usize,
        expected: Resource,
        base: usize,
        offset: u64,
        len: usize,
    ) -> Option<u64> {
        // Only zero-offset, full-file views have the file-relative layout.
        if self.objects.get(&object) != Some(&expected)
            || base == 0
            || offset != 0
            || (len != 0 && len != expected.length)
            || base.checked_add(expected.length).is_none()
        {
            return None;
        }
        self.views.remove(&base);
        if self.views.len() >= LIMIT {
            return None;
        }
        self.next_ticket = self.next_ticket.wrapping_add(1);
        let generation = self.next_ticket;
        self.views.insert(
            base,
            View {
                resource: expected,
                generation,
            },
        );
        Some(generation)
    }

    fn close(&mut self, handle: usize) {
        self.files.remove(&handle);
        self.objects.remove(&handle);
        // A mapped view outlives both kernel handles. Only unmap retires it.
    }

    fn sample(&self, base: usize, address: usize, len: usize) -> Option<(u64, usize)> {
        let v = self.views.get(&base)?;
        Some((v.generation, v.offset(base, address, len)?))
    }

    // Look up both source ranges with a single bounded address-tree query.
    // No address is dereferenced; the result only names ranges in an
    // owned package image. A draw must still prove its other invariants.
    fn pair(&self, first: usize, second: usize, len: usize) -> Option<(u64, [usize; 2])> {
        let (&base, view) = self.views.range(..=first.max(second)).next_back()?;
        let offsets = [
            view.offset(base, first, len)?,
            view.offset(base, second, len)?,
        ];
        Some((view.generation, offsets))
    }
}

pub(crate) unsafe fn install(module: Handle) {
    // All four functions are needed for meaningful lifetime diagnostics. A
    // partial installation forwards untouched; the wrapper is never used to
    // change the original return value or file mapping request.
    let hooks = [
        ("CreateFileMappingA", create_mapping as Handle, &CREATE),
        ("MapViewOfFile", map_view as Handle, &MAP),
        ("UnmapViewOfFile", unmap_view as Handle, &UNMAP),
        ("CloseHandle", close_handle as Handle, &CLOSE),
    ];
    let mut count = 0;
    for (name, replacement, original) in hooks {
        match unsafe { iat::hook_import(module, "KERNEL32.dll", name, replacement) } {
            Ok(slot) => {
                original.store(slot.original(), Ordering::Release);
                count += 1;
            }
            Err(error) => log::warn(format!("geometry mapping trace: {name} not armed: {error}")),
        }
    }
    ENABLED.store(count == 4, Ordering::Release);
    log::info(format!("geometry mapping trace armed: {count}/4 imports"));
}

fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

pub(crate) fn observe_package_open(handle: Handle, id: &str) {
    if !enabled() {
        return;
    }
    let error = unsafe { GetLastError() };
    let mut len = 0i64;
    let ok = unsafe { GetFileSizeEx(handle, &mut len) };
    if let Ok(mut state) = STATE.lock() {
        let len = if ok == 0 {
            0
        } else {
            usize::try_from(len).unwrap_or(0)
        };
        state.open(handle as usize, id, len);
    }
    unsafe { SetLastError(error) };
}

pub(crate) fn observe_stock_open() {
    if enabled()
        && let Ok(mut state) = STATE.lock()
    {
        state.reset(None);
    }
}

/// A checked observation made on the reporter, never on a draw decision.
pub(crate) fn sample(
    base: usize,
    addr: usize,
    len: usize,
    memory_type: u32,
) -> Option<(u64, usize)> {
    if !enabled() || memory_type != MEM_MAPPED {
        return None;
    }
    STATE.lock().ok()?.sample(base, addr, len)
}

/// Cheap provenance for visibility-only comparison. Does not read
/// the mapped address and does not pin the view after returning.
pub(super) fn pair(first: u32, second: u32, len: usize) -> Option<(u64, [usize; 2])> {
    if !enabled() {
        return None;
    }
    STATE
        .try_lock()
        .ok()?
        .pair(first as usize, second as usize, len)
}

pub(super) fn view_extent(generation: u64) -> Option<(usize, usize)> {
    let state = STATE.lock().ok()?;
    state.views.iter().find_map(|(&base, view)| {
        (view.generation == generation).then_some((base, view.resource.length))
    })
}

unsafe extern "system" fn create_mapping(
    file: Handle,
    security: *mut c_void,
    protect: u32,
    high: u32,
    low: u32,
    name: *const u8,
) -> Handle {
    let original: CreateMapping = unsafe { core::mem::transmute(CREATE.load(Ordering::Acquire)) };
    let before = unsafe { GetLastError() };
    let resource = if enabled() && high == 0 && low == 0 && name.is_null() {
        STATE
            .lock()
            .ok()
            .and_then(|state| state.files.get(&(file as usize)).copied())
    } else {
        None
    };
    unsafe { SetLastError(before) };
    let result = unsafe { original(file, security, protect, high, low, name) };
    let after = unsafe { GetLastError() };
    if !result.is_null()
        && let Some(resource) = resource
        && let Ok(mut state) = STATE.lock()
    {
        state.create(file as usize, resource, result as usize);
    }
    unsafe { SetLastError(after) };
    result
}

unsafe extern "system" fn map_view(
    object: Handle,
    access: u32,
    high: u32,
    low: u32,
    len: usize,
) -> *mut c_void {
    let original: MapView = unsafe { core::mem::transmute(MAP.load(Ordering::Acquire)) };
    let before = unsafe { GetLastError() };
    let resource = if enabled() {
        STATE
            .lock()
            .ok()
            .and_then(|state| state.objects.get(&(object as usize)).copied())
    } else {
        None
    };
    unsafe { SetLastError(before) };
    let result = unsafe { original(object, access, high, low, len) };
    let after = unsafe { GetLastError() };
    if !result.is_null()
        && let Some(resource) = resource
    {
        let pos = (u64::from(high) << 32) | u64::from(low);
        let observation = STATE.lock().ok().and_then(|mut state| {
            let generation = state.map(object as usize, resource, result as usize, pos, len)?;
            Some((state.current_id.clone()?, state.generation, generation))
        });
        if let Some((id, session, generation)) = observation {
            log::info(format!(
                "geometry mapping live: package={id} session={session} view={generation} base={:08x} bytes={}",
                result as usize, resource.length
            ));
        }
    }
    unsafe { SetLastError(after) };
    result
}

unsafe extern "system" fn unmap_view(base: *const c_void) -> i32 {
    let original: UnmapView = unsafe { core::mem::transmute(UNMAP.load(Ordering::Acquire)) };
    let before = unsafe { GetLastError() };
    // Retire before calling the system, even if unmap later fails. A failed
    // observation must not resurrect a potentially stale mapping.
    let retired = if enabled() {
        STATE
            .lock()
            .ok()
            .and_then(|mut state| state.views.remove(&(base as usize)))
    } else {
        None
    };
    unsafe { SetLastError(before) };
    let result = unsafe { original(base) };
    let after = unsafe { GetLastError() };
    if let Some(view) = retired {
        log::info(format!(
            "geometry mapping retired: view={} base={:08x} native_result={result}",
            view.generation, base as usize
        ));
    }
    unsafe { SetLastError(after) };
    result
}

unsafe extern "system" fn close_handle(handle: Handle) -> i32 {
    let original: Close = unsafe { core::mem::transmute(CLOSE.load(Ordering::Acquire)) };
    let before = unsafe { GetLastError() };
    if enabled()
        && let Ok(mut state) = STATE.lock()
    {
        state.close(handle as usize);
    }
    unsafe { SetLastError(before) };
    unsafe { original(handle) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(s: &mut Mappings, handle: usize, id: &str, len: usize) -> Resource {
        s.open(handle, id, len);
        s.files[&handle]
    }

    #[test]
    fn closing_handles_keeps_the_view_and_unmap_revokes_it() {
        let mut s = Mappings::new();
        let data = open(&mut s, 5, "unfamiliar-package", 1000);
        assert!(s.create(5, data, 9));
        let generation = s.map(9, s.objects[&9], 0x20000, 0, 0).unwrap();
        s.close(5);
        s.close(9);
        assert_eq!(s.sample(0x20000, 0x20010, 32), Some((generation, 16)));
        assert!(s.sample(0x20000, 0x20000 + 999, 2).is_none());
        s.views.remove(&0x20000);
        assert!(s.sample(0x20000, 0x20010, 32).is_none());
    }

    #[test]
    fn new_track_reclaims_address_with_different_length_and_generation() {
        let mut s = Mappings::new();
        let a = open(&mut s, 5, "detailed-a", 1000);
        assert!(s.create(5, a, 9));
        let first_object = s.objects[&9];
        let first = s.map(9, first_object, 0x20000, 0, 1000).unwrap();
        let b = open(&mut s, 5, "detailed-b", 2000);
        assert!(s.sample(0x20000, 0x20010, 32).is_none());
        assert!(!s.create(5, a, 9));
        assert!(s.create(5, b, 9));
        assert!(s.map(9, first_object, 0x20000, 0, 0).is_none());
        let next = s.map(9, s.objects[&9], 0x20000, 0, 0).unwrap();
        assert_ne!(next, first);
        assert_eq!(s.sample(0x20000, 0x20000 + 1500, 32), Some((next, 1500)));
        s.reset(None);
        assert!(s.sample(0x20000, 0x20010, 32).is_none());
    }

    #[test]
    fn partial_nonzero_offset_and_unrelated_views_have_no_identity() {
        let mut s = Mappings::new();
        let a = open(&mut s, 55, "future", 1000);
        assert!(s.create(55, a, 99));
        let object = s.objects[&99];
        assert!(s.map(78, object, 0x20000, 0, 1000).is_none());
        assert!(s.map(99, object, 0x20000, 0, 999).is_none());
        assert!(s.map(99, object, 0x20000, 0x10000, 1000).is_none());
        assert!(s.map(99, object, usize::MAX - 500, 0, 0).is_none());
        assert!(s.sample(0x20000, 0x20000, 32).is_none());
    }

    #[test]
    fn fast_sources_require_one_current_mapping_and_complete_ranges() {
        let mut s = Mappings::new();
        let data = open(&mut s, 5, "unfamiliar-package", 1000);
        assert!(s.create(5, data, 9));
        let root = s.objects[&9];
        let first = s.map(9, root, 0x20000, 0, 0).unwrap();
        let second = s.map(9, root, 0x30000, 0, 0).unwrap();

        assert_eq!(s.pair(0x20010, 0x20020, 16), Some((first, [16, 32])));
        assert_eq!(s.pair(0x20020, 0x20010, 16), Some((first, [32, 16])));
        assert_eq!(s.pair(0x30010, 0x30000, 16), Some((second, [16, 0])));
        assert_eq!(s.pair(0x20010, 0x30000, 16), None);
        assert_eq!(s.pair(0x20010, 0x20000 + 999, 16), None);
        assert_eq!(s.pair(0x20010, 0x20000, 0), None);
        assert_eq!(s.pair(0, 0x20000, 16), None);
        assert_eq!(s.pair(0x20010, usize::MAX, 16), None);
        s.views.remove(&0x20000);
        assert_eq!(s.pair(0x20010, 0x20020, 16), None);
        let fresh = s.map(9, root, 0x20000, 0, 0).unwrap();
        assert_ne!(fresh, first);
        assert_eq!(s.pair(0x20010, 0x20020, 16), Some((fresh, [16, 32])));
        s.reset(None);
        assert_eq!(s.pair(0x20010, 0x20020, 16), None);
    }

    #[test]
    fn native_windows_view_is_observed_only_until_unmap() {
        use std::{fs::OpenOptions, os::windows::io::AsRawHandle};
        unsafe extern "system" {
            fn CreateFileMappingA(
                file: Handle,
                security: *mut c_void,
                protect: u32,
                high: u32,
                low: u32,
                name: *const u8,
            ) -> Handle;
            fn MapViewOfFile(
                object: Handle,
                access: u32,
                high: u32,
                low: u32,
                len: usize,
            ) -> *mut c_void;
            fn UnmapViewOfFile(base: *const c_void) -> i32;
            fn CloseHandle(handle: Handle) -> i32;
        }

        let path =
            std::env::temp_dir().join(format!("nfs5-mapping-test-{}.bin", std::process::id()));
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        f.set_len(4096).unwrap();
        let file = f.as_raw_handle();
        CREATE.store(CreateFileMappingA as *const () as usize, Ordering::Release);
        MAP.store(MapViewOfFile as *const () as usize, Ordering::Release);
        UNMAP.store(UnmapViewOfFile as *const () as usize, Ordering::Release);
        CLOSE.store(CloseHandle as *const () as usize, Ordering::Release);
        ENABLED.store(true, Ordering::Release);

        unsafe { SetLastError(1234) };
        observe_package_open(file, "generated-fixture");
        let preserved = unsafe { GetLastError() };
        let object =
            unsafe { create_mapping(file, core::ptr::null_mut(), 2, 0, 0, core::ptr::null()) };
        let view = unsafe { map_view(object, 4, 0, 0, 4096) };
        let base = view as usize;
        let info = iat::allocation_info(base + 64);
        let at_offset = sample(base, base + 64, 32, MEM_MAPPED);
        let closed = unsafe { close_handle(object) };
        let after_close = sample(base, base + 64, 32, MEM_MAPPED);
        let addresses = [(base + 64) as u32, (base + 128) as u32];
        assert_eq!(
            pair(addresses[0], addresses[1], 16),
            at_offset.map(|(g, _)| (g, [64, 128]))
        );
        if std::env::var_os("NFS5_BENCH_MAPPING").is_some() {
            use std::{hint::black_box, time::Instant};
            let compare = |fast| {
                let t = Instant::now();
                let mut checksum = 0;
                for i in 0..100_000 {
                    let [a, b] = black_box(addresses.map(|a| a + ((i % 64) * 4)));
                    let offsets = if fast {
                        pair(a, b, 16).unwrap().1
                    } else {
                        [a, b].map(|a| {
                            let (base, kind) = iat::allocation_info(a as usize).unwrap();
                            let at = sample(base, a as usize, 16, kind).unwrap().1;
                            let mut bytes = [0; 16];
                            assert!(crate::patch::read_bytes(a as usize, &mut bytes));
                            black_box(bytes);
                            at
                        })
                    };
                    checksum += black_box(offsets[0] + offsets[1]);
                }
                (checksum, t.elapsed())
            };
            let (before, slow) = compare(false);
            let (after, fast) = compare(true);
            assert_eq!(before, after);
            eprintln!("100000 source pairs: detailed {slow:?}, offsets-only {fast:?}");
        }
        let unmapped = unsafe { unmap_view(view) };
        let after_unmap = sample(base, base + 64, 32, MEM_MAPPED);
        assert!(pair(addresses[0], addresses[1], 16).is_none());
        observe_stock_open();
        ENABLED.store(false, Ordering::Release);
        drop(f);
        std::fs::remove_file(path).unwrap();

        assert_eq!(preserved, 1234);
        assert!(closed != 0 && unmapped != 0);
        assert_eq!(info, Some((base, MEM_MAPPED)));
        assert_eq!(at_offset.map(|(_, off)| off), Some(64));
        assert_eq!(after_close, at_offset);
        assert_eq!(after_unmap, None);
    }
}
