//! Bounded samples of the actual native position transform, with no D3D calls.
//! These are evidence for projection analysis, never inputs to culling.

use core::ffi::c_void;
use std::fmt::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use super::{mapped_track, pass_trace, pre_gather};
use crate::{iat, log, patch};

const TRANSFORM_SITE: usize = 0x0054_0C64;
const TRANSFORM_ENTRY: usize = 0x0053_85B0;
const MATRIX_POINTER: usize = 0x005D_EA58;
const MAX_RECTS: usize = 8;
const PER_RECT: usize = 16;
const MAX_RECORDS: u32 = (MAX_RECTS * PER_RECT) as u32;
type Transform = unsafe extern "C" fn(u32, i32, *const c_void, *mut c_void) -> u32;
static LAST_CLIP: AtomicU32 = AtomicU32::new(0);
static CAPTURED: AtomicU32 = AtomicU32::new(0);
static ATTEMPTS: AtomicU32 = AtomicU32::new(0);
static PENDING: Mutex<TraceQueue> = Mutex::new(TraceQueue::new());

struct TraceQueue {
    budgets: Vec<([i32; 4], usize)>,
    pending: Vec<Snapshot>,
}

impl TraceQueue {
    const fn new() -> Self {
        Self {
            budgets: Vec::new(),
            pending: Vec::new(),
        }
    }

    fn accepts(&self, rect: [i32; 4]) -> bool {
        self.budgets.iter().find(|(r, _)| *r == rect).map_or_else(
            || self.budgets.len() < MAX_RECTS,
            |(_, count)| *count < PER_RECT,
        )
    }

    fn spend(&mut self, rect: [i32; 4]) -> bool {
        if !self.accepts(rect) {
            return false;
        }
        if let Some((_, count)) = self.budgets.iter_mut().find(|(r, _)| *r == rect) {
            *count += 1;
        } else {
            self.budgets.push((rect, 1));
        }
        true
    }
}

unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(error: u32);
}

struct Snapshot {
    clip: u32,
    rect: [i32; 4],
    targets: Option<super::target_trace::TargetBinding>,
    view: u64,
    offset: usize,
    mode: u32,
    count: i32,
    result: u32,
    matrix: [u8; 64],
    input: [u8; 16],
    output: [u8; 16],
}

pub(crate) unsafe fn install() {
    match unsafe {
        patch::redirect(
            TRANSFORM_SITE,
            TRANSFORM_ENTRY,
            transform as *const () as usize,
        )
    } {
        Ok(_) => log::info("geometry transform trace armed: native position transform"),
        Err(error) => log::warn(format!("geometry transform trace not armed: {error}")),
    }
}

fn read_exact<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    (address >= 0x10000 && patch::read_bytes(address, &mut bytes)).then_some(bytes)
}

/// Read only the active view's independently verified affine transform field.
pub(super) fn camera_words() -> Option<[u8; 64]> {
    let address = u32::from_le_bytes(read_exact(MATRIX_POINTER)?) as usize;
    let matrix = read_exact(address)?;
    plausible_matrix(&matrix).then_some(matrix)
}

fn begin(mode: u32, count: i32, input: usize) -> Option<Snapshot> {
    let clip = pass_trace::SEQUENCE.load(Ordering::Acquire);
    if clip == 0
        || count <= 0
        || count > 0x0100_0000
        || !pre_gather::package_sampling()
        || CAPTURED.load(Ordering::Relaxed) >= MAX_RECORDS
        || LAST_CLIP.load(Ordering::Relaxed) == clip
    {
        return None;
    }
    let rect = pass_trace::lookup(clip)?;
    if !PENDING.try_lock().ok()?.accepts(rect) {
        LAST_CLIP.store(clip, Ordering::Relaxed);
        return None;
    }
    let (base, kind) = iat::allocation_info(input)?;
    let (view, offset) = mapped_track::sample(base, input, 16, kind)?;
    let matrix = camera_words()?;
    let bytes = read_exact(input)?;
    if pass_trace::SEQUENCE.load(Ordering::Acquire) != clip {
        return None;
    }
    LAST_CLIP.store(clip, Ordering::Relaxed);
    Some(Snapshot {
        clip,
        rect,
        targets: super::target_trace::current(),
        view,
        offset,
        mode,
        count,
        result: 0,
        matrix,
        input: bytes,
        output: [0; 16],
    })
}

fn plausible_matrix(matrix: &[u8; 64]) -> bool {
    matrix
        .as_chunks::<4>()
        .0
        .iter()
        .all(|b| f32::from_le_bytes(*b).is_finite())
        && matrix.iter().any(|b| *b != 0)
}

#[inline]
unsafe fn run(
    native: Transform,
    mode: u32,
    count: i32,
    input: *const c_void,
    output: *mut c_void,
) -> u32 {
    // At most one successful lookup per clip mark and a fixed trace cap.
    // The disabled path only checks atomics and calls the original function.
    let enabled = pre_gather::package_sampling()
        && CAPTURED.load(Ordering::Relaxed) < MAX_RECORDS
        && ATTEMPTS.fetch_add(1, Ordering::Relaxed) & 63 == 0;
    let mut snapshot = if enabled {
        let before = unsafe { GetLastError() };
        let observed = begin(mode, count, input as usize);
        unsafe { SetLastError(before) };
        observed
    } else {
        None
    };
    let result = unsafe { native(mode, count, input, output) };
    if let Some(mut observed) = snapshot.take() {
        let after = unsafe { GetLastError() };
        if let Some(bytes) = read_exact(output as usize)
            && pass_trace::SEQUENCE.load(Ordering::Acquire) == observed.clip
            && let Ok(mut pending) = PENDING.try_lock()
            && pending.spend(observed.rect)
        {
            observed.result = result;
            if observed.targets != super::target_trace::current() {
                observed.targets = None;
            }
            observed.output = bytes;
            pending.pending.push(observed);
            CAPTURED.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { SetLastError(after) };
    }
    result
}

unsafe extern "C" fn transform(
    mode: u32,
    count: i32,
    input: *const c_void,
    output: *mut c_void,
) -> u32 {
    let native: Transform = unsafe { core::mem::transmute(TRANSFORM_ENTRY) };
    unsafe { run(native, mode, count, input, output) }
}

use nfs5_custom_tracks_core::track_primitives::{PackageGroup, PackageGroups};

/// One active mapped view. The trace worker alone owns this cache; list
/// construction and memory allocation never run in the transform hook.
#[derive(Default)]
pub(super) struct GroupObserver {
    attempted: Option<u64>,
    indexed: Option<(Vec<u8>, PackageGroups)>,
}

impl GroupObserver {
    fn load(&mut self, view: u64) -> Option<(&[u8], &PackageGroups)> {
        const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;
        let (base, len) = mapped_track::view_extent(view)?;
        if self.attempted != Some(view) {
            self.attempted = Some(view);
            self.indexed = None;
            if len > MAX_PACKAGE_BYTES {
                return None;
            }
            let mut image = vec![0; len];
            if !patch::read_bytes(base, &mut image)
                || mapped_track::view_extent(view) != Some((base, len))
            {
                return None;
            }
            let groups = PackageGroups::parse(&image)?;
            self.indexed = Some((image, groups));
        }
        let (image, groups) = self.indexed.as_ref()?;
        (mapped_track::view_extent(view) == Some((base, len))).then_some((image, groups))
    }

    fn lookup(&mut self, s: &Snapshot) -> Option<&PackageGroup> {
        let (image, groups) = self.load(s.view)?;
        if image.get(s.offset..s.offset.checked_add(s.input.len())?)? != s.input {
            return None;
        }
        groups.unique(s.offset, usize::try_from(s.count).ok()?)
    }

    pub(super) fn lookup_draw(
        &mut self,
        view: u64,
        diffuse: (usize, [u8; 16]),
        uv: (usize, [u8; 16]),
        count: usize,
    ) -> Option<(&[u8], &PackageGroup)> {
        let (image, groups) = self.load(view)?;
        for (start, bytes) in [diffuse, uv] {
            if image.get(start..start.checked_add(bytes.len())?)? != bytes {
                return None;
            }
        }
        Some((image, groups.unique_draw(diffuse.0, uv.0, Some(count))?))
    }
}

pub(super) fn report(groups: &mut GroupObserver) {
    let samples = if let Ok(mut pending) = PENDING.try_lock() {
        core::mem::take(&mut pending.pending)
    } else {
        return;
    };
    for s in samples {
        let [l, t, r, b] = s.rect;
        let mut line = format!(
            "geometry transform sample: clip={}/{l}/{t}/{r}/{b} view={}/{:08x} mode={:08x} count={} result={:08x}",
            s.clip, s.view, s.offset, s.mode, s.count, s.result
        );
        for (name, bytes) in [
            ("matrix", s.matrix.as_slice()),
            ("in", &s.input),
            ("out", &s.output),
        ] {
            let _ = write!(line, " {name}=");
            for b in bytes {
                let _ = write!(line, "{b:02x}");
            }
        }
        if let Some(t) = s.targets {
            let _ = write!(
                line,
                " target={:08x}/{:08x}/{:08x}/{}",
                t.context, t.color, t.depth, t.count
            );
        }
        if let Some(group) = groups.lookup(&s) {
            let _ = write!(
                line,
                " group={:08x}/{} indexed_vertices={} indexed_corners={}",
                group.primitive_offset,
                group.article,
                group.geometry.corners.len(),
                group.geometry.indices.len()
            );
        }
        log::info(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_late_mirror_has_a_budget_after_main_fills() {
        let main = [0, 0, 2560, 1440];
        let mirror = [918, 0, 1638, 252];
        let mut queue = TraceQueue::new();
        for _ in 0..PER_RECT {
            assert!(queue.spend(main));
        }
        assert!(!queue.spend(main));
        assert!(queue.spend(mirror));
        assert!(queue.accepts(mirror));
    }

    #[test]
    fn plausibility_rejects_nonfinite_or_zero_matrices() {
        let mut data = [0; 64];
        assert!(!plausible_matrix(&data));
        data[60..64].copy_from_slice(&1f32.to_le_bytes());
        assert!(plausible_matrix(&data));
        data[..4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(!plausible_matrix(&data));
    }

    unsafe extern "C" fn native(
        mode: u32,
        count: i32,
        input: *const c_void,
        output: *mut c_void,
    ) -> u32 {
        let first = unsafe { *(input.cast::<u32>()) };
        unsafe {
            *(output.cast::<u32>()) = first ^ count as u32;
        }
        mode ^ 0x100
    }

    #[test]
    fn observation_forwards_cdecl_call_and_preserves_return_and_output() {
        let mut output = 0u32;
        let input = 0x1234u32;
        let result = unsafe {
            run(
                native,
                0x20b,
                3,
                (&raw const input).cast(),
                (&raw mut output).cast(),
            )
        };
        assert_eq!(output, 0x1237);
        assert_eq!(result, 0x30b);
    }
}
