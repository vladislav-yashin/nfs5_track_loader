//! Opt-in, bounded parity probe for the original DX11 mesh append routine.
//! In shadow mode native code alone writes the output. The experimental mode preserves the same queue.

use core::ffi::c_void;
use std::{
    sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*},
    thread,
    time::{Duration, Instant},
};

use super::{arm, native_append, native_reserve, slots};
use crate::{iat, log, patch};

type Init = unsafe extern "system" fn() -> u32;
type Mesh = unsafe extern "thiscall" fn(*mut c_void, *const u8, *const i32, i32, i32);
const INIT_SITE: usize = 0x0057_58C3;
const EXPORT_INIT: usize = 0xce14;
const EXPORT_DRAW: usize = 0xcd81;
const MESH_SITE: usize = 0xcd9f;
const MESH_ENTRY: usize = 0x6792;
const STATE_WORDS: usize = 0x1a0;
const FOG_STATE: usize = 0x88a0;
const FOG_BYTES: usize = 0x107;
const MAX_TRIANGLES: usize = 96;
const MAX_SOURCE: usize = 2048;
const MAX_ATTEMPTS: u32 = 1536;
const PERIOD_MASK: u32 = 4095;
const SHADOW_DURATION: Duration = Duration::from_secs(180);
static DRIVER: AtomicUsize = AtomicUsize::new(0);
static FAST: AtomicBool = AtomicBool::new(false);
static AB: AtomicBool = AtomicBool::new(false);

pub(super) fn phase() -> u32 {
    PHASE.load(Relaxed)
}
static RENDER_THREAD: AtomicU32 = AtomicU32::new(0);
static FAST_DRAWS: AtomicU32 = AtomicU32::new(0);
static FAST_TRIANGLES: AtomicU32 = AtomicU32::new(0);
static FALLBACK_DRAWS: AtomicU32 = AtomicU32::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static PHASE: AtomicU32 = AtomicU32::new(0);
static CADENCE: AtomicU32 = AtomicU32::new(0);
static ATTEMPTS: AtomicU32 = AtomicU32::new(0);
static REASONS: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
static MATCHED: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static MISMATCHED: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static CORNERS: AtomicU32 = AtomicU32::new(0);
static VERIFIED_CORNERS_BY_MODE: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static UNIQUE_CORNERS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static MAX_MATCHED_TRIANGLES: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" {
    fn GetLastError() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn SetLastError(error: u32);
}

pub(crate) fn select_track(custom: bool) {
    if !ENABLED.load(Relaxed) {
        return;
    }
    let mut old = PHASE.load(Relaxed);
    loop {
        let next = (old.wrapping_add(2) & !1) | u32::from(custom);
        match PHASE.compare_exchange_weak(old, next, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(latest) => old = latest,
        }
    }
}

pub(crate) unsafe fn install(fast: bool, ab: bool) {
    AB.store(ab, Release);
    FAST.store(fast, Release);
    match unsafe {
        patch::redirect_slot_call(
            INIT_SITE,
            arm::slot_call(slots::INIT),
            init as *const () as usize,
        )
    } {
        Ok(_) => log::info("mesh append shadow: original-driver init gate armed"),
        Err(error) => log::warn(format!("mesh append shadow not armed: {error}")),
    }
}

unsafe extern "system" fn init() -> u32 {
    let entry = unsafe { patch::read_u32(slots::INIT) } as usize;
    if entry == 0 {
        return 0;
    }
    let error = unsafe { GetLastError() };
    RENDER_THREAD.store(unsafe { GetCurrentThreadId() }, Release);
    unsafe { arm_driver(entry) };
    unsafe { SetLastError(error) };
    let original: Init = unsafe { core::mem::transmute(entry) };
    unsafe { original() }
}

fn check<const N: usize>(address: usize, expected: &[u8; N]) -> bool {
    let mut bytes = [0; N];
    patch::read_bytes(address, &mut bytes) && bytes == *expected
}

pub(super) fn reference_file(path: &str) -> bool {
    use std::io::Read;
    const SIZE: usize = 215_552;
    const FILE_FINGERPRINT: u64 = 0x2d7f_e6cd_4625_6c8c;
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut buffer = Vec::with_capacity(SIZE + 1);
    file.take((SIZE + 1) as u64)
        .read_to_end(&mut buffer)
        .is_ok()
        && buffer.len() == SIZE
        && buffer
            .into_iter()
            .fold(0xcbf2_9ce4_8422_2325, |acc: u64, b| {
                (acc ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
            })
            == FILE_FINGERPRINT
}

unsafe fn arm_driver(entry: usize) {
    ENABLED.store(false, Release);
    let Some(module) = (unsafe { iat::module_of(entry) }) else {
        return;
    };
    let Some(path) = (unsafe { iat::module_path(module) }) else {
        return;
    };
    let base = module as usize;
    if !path
        .rsplit(['/', '\\'])
        .next()
        .is_some_and(|x| x.eq_ignore_ascii_case("dx11z.dll"))
        || !reference_file(&path)
        || base.checked_add(EXPORT_INIT) != Some(entry)
        || unsafe { iat::export_address(base, "_THRASH_init@0") } != Some(entry as u32)
        || unsafe { iat::export_address(base, "_THRASH_drawtrimesh@12") }
            != Some((base + EXPORT_DRAW) as u32)
        || !check(
            base + MESH_ENTRY,
            &[
                0x55, 0x8b, 0xec, 0x83, 0xec, 0x14, 0x83, 0x7d, 0x08, 0x00, 0x57, 0x8b, 0xf9,
            ],
        )
        || !check(
            base + 0x425f,
            &[
                0x55, 0x8b, 0xec, 0x56, 0x8b, 0xf1, 0x57, 0x80, 0xbe, 0x40, 0x8a, 0, 0, 0, 0x74,
                0x07, 0x6a, 0, 0xe8, 0x43, 0x6c, 0, 0,
            ],
        )
        || !check(
            base + 0x8aaa,
            &[
                0x80, 0xbe, 0xa5, 0x88, 0, 0, 0, 0x58, 0x6a, 0x28, 0x59, 0x0f, 0x45, 0xc1,
            ],
        )
    {
        log::info("mesh append shadow skipped: unverified DX11 driver or build");
        return;
    }
    let old = DRIVER.load(Acquire);
    if old != 0 && old != base {
        log::info("mesh append shadow skipped: driver module changed");
        return;
    }
    if old == base {
        let disp = (mesh as *const () as usize as u32)
            .wrapping_sub((base + MESH_SITE + 5) as u32)
            .to_le_bytes();
        if check(
            base + MESH_SITE,
            &[0xe8, disp[0], disp[1], disp[2], disp[3]],
        ) {
            ENABLED.store(true, Release);
            return;
        }
    }
    ORIGINAL.store(base + MESH_ENTRY, Release);
    if let Err(error) = unsafe {
        patch::redirect(
            base + MESH_SITE,
            base + MESH_ENTRY,
            mesh as *const () as usize,
        )
    } {
        log::warn(format!("mesh append shadow not armed: {error}"));
        return;
    }
    DRIVER.store(base, Release);
    if AB.load(Relaxed) && old == 0 {
        unsafe { super::append_ab::install(base) };
    }
    ENABLED.store(true, Release);
    if old == 0
        && let Err(error) = thread::Builder::new()
            .name("nfs5-mesh-shadow".into())
            .spawn(report)
    {
        ENABLED.store(false, Release);
        log::warn(format!("mesh append shadow disabled: {error}"));
        return;
    }
    log::info(if FAST.load(Relaxed) {
        "native append fast armed: validated 32-byte clean queue only"
    } else {
        "mesh append shadow armed: native output remains active"
    });
}

fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    (address >= 0x10000
        && address.checked_add(N).is_some()
        && patch::read_bytes(address, &mut bytes))
    .then_some(bytes)
}

fn word(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("bounded field")) as usize
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Queue {
    vb: usize,
    ve: usize,
    vc: usize,
    ib: usize,
    ie: usize,
    ic: usize,
    topology: usize,
}

impl Queue {
    fn read(ptr: usize) -> Option<Self> {
        let b = read::<STATE_WORDS>(ptr)?;
        Some(Self {
            vb: word(&b, 0x180),
            ve: word(&b, 0x184),
            vc: word(&b, 0x188),
            ib: word(&b, 0x18c),
            ie: word(&b, 0x190),
            ic: word(&b, 0x194),
            topology: word(&b, 0x198),
        })
    }

    fn advanced(self, corners: usize) -> Option<Self> {
        let ve = self.ve.checked_add(corners.checked_mul(40)?)?;
        let ie = self.ie.checked_add(corners.checked_mul(2)?)?;
        (self.vb >= 0x10000
            && self.ib >= 0x10000
            && self.ve >= self.vb
            && self.ie >= self.ib
            && ve <= self.vc
            && ie <= self.ic)
            .then_some(Self { ve, ie, ..self })
    }
}

#[derive(Clone, Copy)]
enum Skip {
    Shape,
    State,
    Boundary,
    Read,
    Changed,
}

struct Expected {
    before: Queue,
    after: Queue,
    output: Vec<[u32; 10]>,
    indices: Vec<u16>,
    mode: usize,
}

fn begin(
    driver: usize,
    vertices: usize,
    indices: usize,
    triangles: i32,
    index_stride: i32,
) -> Result<Expected, Skip> {
    if !(1..=MAX_TRIANGLES as i32).contains(&triangles)
        || index_stride != 3
        || indices < 0x10000
        || vertices < 0x10000
    {
        return Err(Skip::Shape);
    }
    let count = triangles as usize * 3;
    let q = Queue::read(driver).ok_or(Skip::Read)?;
    let dirty = read::<1>(driver.checked_add(0x8a40).ok_or(Skip::Read)?).ok_or(Skip::Read)?[0] != 0;
    let budget = native_reserve::consecutive_triangles(native_reserve::QueueSnapshot {
        state_dirty: dirty,
        topology_matches: q.topology == 1,
        vertex_begin: q.vb,
        vertex_end: q.ve,
        index_begin: q.ib,
        index_end: q.ie,
    });
    if budget < triangles as usize {
        return Err(Skip::Boundary);
    }
    let after = q.advanced(count).ok_or(Skip::Boundary)?;
    let flags =
        read::<FOG_BYTES>(driver.checked_add(FOG_STATE).ok_or(Skip::Read)?).ok_or(Skip::Read)?;
    if flags[4..7].iter().any(|&val| val > 1) {
        return Err(Skip::State);
    }
    let words = if flags[5] == 0 { 8 } else { 10 };
    let fog = flags[6] != 0;
    let depth_bias = f32::from_bits(word(&flags, 0) as u32);
    if !depth_bias.is_finite() || depth_bias.abs() > 2.0 {
        return Err(Skip::State);
    }
    let table = if fog {
        Some(flags[7..].try_into().expect("256 byte table"))
    } else {
        None
    };
    let mut ib = [0u8; MAX_TRIANGLES * 3 * 4];
    if !patch::read_bytes(indices, &mut ib[..count * 4]) {
        return Err(Skip::Read);
    }
    let mut ix = [0i32; MAX_TRIANGLES * 3];
    for (dst, src) in ix.iter_mut().zip(ib[..count * 4].as_chunks::<4>().0) {
        *dst = i32::from_le_bytes(*src);
    }
    let ix = &ix[..count];
    if ix.iter().any(|&i| i < 0 || i as usize >= MAX_SOURCE) {
        return Err(Skip::Shape);
    }
    let max = ix.iter().copied().max().ok_or(Skip::Shape)? as usize;
    let mut vb = vec![0u8; (max + 1) * words * 4];
    if !patch::read_bytes(vertices, &mut vb) {
        return Err(Skip::Read);
    }
    let input: Vec<_> = vb
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u32::from_le_bytes(*p))
        .collect();
    if ix.iter().any(|&i| {
        let z = f32::from_bits(input[i as usize * words + 2]);
        !z.is_finite() || z.abs() > 16.0
    }) {
        return Err(Skip::State);
    }
    let mut output = vec![[0; 10]; count];
    let mut idx = vec![0; count];
    native_append::append(
        &input,
        ix,
        native_append::AppendState {
            words,
            depth_bias,
            force_white: flags[4] != 0,
            fog_table: table,
        },
        &mut output,
        &mut idx,
        (q.ve - q.vb) / 40,
    )
    .ok_or(Skip::Shape)?;
    Ok(Expected {
        before: q,
        after,
        output,
        indices: idx,
        mode: usize::from(words == 10) * 2 + usize::from(fog),
    })
}

// Counts exact packed values only after the native queue has been checked.
fn distinct_packed_vertices(rows: &[[u32; 10]]) -> usize {
    rows.iter().collect::<std::collections::HashSet<_>>().len()
}

fn finish(driver: usize, sample: Expected) -> Result<(), Skip> {
    if Queue::read(driver) != Some(sample.after) {
        return Err(Skip::Changed);
    }
    let mut vertices = vec![0u8; sample.output.len() * 40];
    let mut indices = vec![0u8; sample.indices.len() * 2];
    if !patch::read_bytes(sample.before.ve, &mut vertices)
        || !patch::read_bytes(sample.before.ie, &mut indices)
    {
        return Err(Skip::Read);
    }
    let same_v = sample
        .output
        .iter()
        .flatten()
        .flat_map(|w| w.to_le_bytes())
        .eq(vertices);
    let same_i = sample
        .indices
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .eq(indices);
    if same_v && same_i {
        let unique = distinct_packed_vertices(&sample.output);
        UNIQUE_CORNERS[sample.mode].fetch_add(unique as u32, Relaxed);
        VERIFIED_CORNERS_BY_MODE[sample.mode].fetch_add(sample.output.len() as u32, Relaxed);
        MATCHED[sample.mode].fetch_add(1, Relaxed);
        CORNERS.fetch_add(sample.output.len() as u32, Relaxed);
        MAX_MATCHED_TRIANGLES.fetch_max(sample.output.len() as u32 / 3, Relaxed);
    } else {
        MISMATCHED[sample.mode].fetch_add(1, Relaxed);
    }
    Ok(())
}

#[inline]
fn mxcsr() -> u32 {
    let mut value = 0u32;
    unsafe {
        core::arch::asm!("stmxcsr [{}]", in(reg) &mut value, options(nostack,preserves_flags));
    }
    value
}

#[inline]
fn restore_mxcsr(value: u32) {
    unsafe {
        core::arch::asm!("ldmxcsr [{}]", in(reg) &value, options(nostack,preserves_flags,readonly));
    }
}

/// Write only the same clean, already-reserved queue that the native routine
/// would use. Stock assets and native material/flush functions are untouched.
///
/// SAFETY: the addresses and ABI must come from the verified original mesh
/// export on its owning thread. The code only reads index and vertex records
/// also required by the original call, and does not create references to
/// unreferenced staging bytes.
unsafe fn try_fast_mesh(
    driver: usize,
    vertices: usize,
    indices: usize,
    triangles: i32,
    index_stride: i32,
) -> bool {
    const STAGING_BYTES: usize = 0xfc00;
    let valid_shape = (1..=MAX_TRIANGLES as i32).contains(&triangles)
        && index_stride == 3
        && vertices >= 0x10000
        && driver >= 0x10000
        && vertices.is_multiple_of(4)
        && indices.is_multiple_of(4)
        && vertices.checked_add(STAGING_BYTES) == Some(indices);
    if !valid_shape {
        return false;
    }
    let count = triangles as usize * 3;
    let d = driver as *mut u8;
    let field = |at| unsafe { d.add(at).cast::<u32>().read() } as usize;
    if unsafe { d.add(0x8a40).read() } != 0
        || field(0x198) != 1
        || unsafe { d.add(0x88a5).read() } != 0
        || unsafe { d.add(0x88a6).read() } != 0
        || unsafe { d.add(0x88a4).read() } > 1
    {
        return false;
    }
    let bias = f32::from_bits(field(0x88a0) as u32);
    if !bias.is_finite() || bias.abs() > 2.0 || mxcsr() & 0x1f80 != 0x1f80 {
        return false;
    }
    let q = Queue {
        vb: field(0x180),
        ve: field(0x184),
        vc: field(0x188),
        ib: field(0x18c),
        ie: field(0x190),
        ic: field(0x194),
        topology: 1,
    };
    let Some(next) = q.advanced(count) else {
        return false;
    };
    if !q.ve.is_multiple_of(4)
        || !q.ie.is_multiple_of(2)
        || native_reserve::consecutive_triangles(native_reserve::QueueSnapshot {
            state_dirty: false,
            topology_matches: true,
            vertex_begin: q.vb,
            vertex_end: q.ve,
            index_begin: q.ib,
            index_end: q.ie,
        }) < triangles as usize
    {
        return false;
    }
    let Some(index_end) = indices.checked_add(count * 4) else {
        return false;
    };
    let Some(object_end) = driver.checked_add(0x8a41) else {
        return false;
    };
    let disjoint = |a, b, c, e| b <= c || e <= a;
    if !disjoint(q.ve, next.ve, q.ie, next.ie)
        || !disjoint(q.ve, next.ve, vertices, index_end)
        || !disjoint(q.ie, next.ie, vertices, index_end)
        || !disjoint(q.ve, next.ve, driver, object_end)
        || !disjoint(q.ie, next.ie, driver, object_end)
    {
        return false;
    }
    let ix = indices as *const i32;
    // Validate all input before any output is touched. Only examine individual
    // vertex records addressed by the native index stream.
    for i in 0..count {
        let index = unsafe { ix.add(i).read() };
        if index < 0 || index as usize >= STAGING_BYTES / 32 {
            return false;
        }
        let src = (vertices + index as usize * 32) as *const u32;
        let z = f32::from_bits(unsafe { src.add(2).read() });
        if !z.is_finite() || z.abs() > 16.0 {
            return false;
        }
    }
    let force_white = unsafe { d.add(0x88a4).read() } != 0;
    let vout = q.ve as *mut [u32; 10];
    let iout = q.ie as *mut u16;
    let base_index = (q.ve - q.vb) / 40;
    for i in 0..count {
        let index = unsafe { ix.add(i).read() } as usize;
        let row = unsafe { ((vertices + index * 32) as *const [u32; 8]).read() };
        let mut out = [0; 10];
        out[..8].copy_from_slice(&row);
        out[2] = (f32::from_bits(row[2]) + bias).to_bits();
        if force_white {
            out[4] = u32::MAX;
        }
        unsafe {
            vout.add(i).write(out);
            iout.add(i).write((base_index + i) as u16);
        }
    }
    unsafe {
        d.add(0x184).cast::<u32>().write(next.ve as u32);
        d.add(0x190).cast::<u32>().write(next.ie as u32);
    }
    true
}
unsafe extern "thiscall" fn mesh(
    driver: *mut c_void,
    vertices: *const u8,
    indices: *const i32,
    triangles: i32,
    index_stride: i32,
) {
    let native: Mesh = unsafe { core::mem::transmute(ORIGINAL.load(Acquire)) };
    let phase = PHASE.load(Relaxed);
    if FAST.load(Acquire) {
        if ENABLED.load(Acquire)
            && phase & 1 != 0
            && (!AB.load(Relaxed) || super::append_ab::fast_window())
            && RENDER_THREAD.load(Acquire) == unsafe { GetCurrentThreadId() }
        {
            if unsafe {
                try_fast_mesh(
                    driver as usize,
                    vertices as usize,
                    indices as usize,
                    triangles,
                    index_stride,
                )
            } {
                FAST_DRAWS.fetch_add(1, Relaxed);
                FAST_TRIANGLES.fetch_add(triangles as u32, Relaxed);
                return;
            }
            FALLBACK_DRAWS.fetch_add(1, Relaxed);
        }
        unsafe {
            native(driver, vertices, indices, triangles, index_stride);
        }
        return;
    }
    if !ENABLED.load(Acquire)
        || phase & 1 == 0
        || ATTEMPTS.load(Relaxed) >= MAX_ATTEMPTS
        || CADENCE
            .fetch_add(1, Relaxed)
            .wrapping_mul(2654435761)
            .rotate_left(11)
            & PERIOD_MASK
            != 0
        || ATTEMPTS.fetch_add(1, Relaxed) >= MAX_ATTEMPTS
    {
        unsafe {
            native(driver, vertices, indices, triangles, index_stride);
        }
        return;
    }
    let error = unsafe { GetLastError() };
    let fp = mxcsr();
    let result = if fp & 0x1f80 == 0x1f80 {
        begin(
            driver as usize,
            vertices as usize,
            indices as usize,
            triangles,
            index_stride,
        )
    } else {
        Err(Skip::State)
    };
    restore_mxcsr(fp);
    unsafe {
        SetLastError(error);
        native(driver, vertices, indices, triangles, index_stride);
    }
    let error = unsafe { GetLastError() };
    let result = result.and_then(|sample| {
        if PHASE.load(Relaxed) == phase {
            finish(driver as usize, sample)
        } else {
            Err(Skip::Changed)
        }
    });
    if let Err(skip) = result {
        REASONS[skip as usize].fetch_add(1, Relaxed);
    }
    unsafe { SetLastError(error) };
}

fn report() {
    let start = Instant::now();
    let mut prev = 0;
    while start.elapsed() < SHADOW_DURATION {
        thread::sleep(Duration::from_secs(2));
        if AB.load(Relaxed) {
            super::append_ab::report();
        }
        if FAST.load(Relaxed) {
            let draws = FAST_DRAWS.load(Relaxed);
            let fallback = FALLBACK_DRAWS.load(Relaxed);
            if draws.wrapping_add(fallback) != prev {
                prev = draws.wrapping_add(fallback);
                log::info(format!(
                    "native append fast: draws={draws} fallback_draws={fallback} triangles={}",
                    FAST_TRIANGLES.load(Relaxed)
                ));
            }
            continue;
        }
        let attempts = ATTEMPTS.load(Relaxed);
        if attempts != prev {
            prev = attempts;
            log::info(format!(
                "mesh append shadow: attempts={attempts} matches={:?} mismatches={:?} skip_shape_state_boundary_read_changed={:?} verified_corners={} largest_match_triangles={} unique_packed_by_mode={:?} verified_by_mode={:?}",
                MATCHED.each_ref().map(|n| n.load(Relaxed)),
                MISMATCHED.each_ref().map(|n| n.load(Relaxed)),
                REASONS.each_ref().map(|n| n.load(Relaxed)),
                CORNERS.load(Relaxed),
                MAX_MATCHED_TRIANGLES.load(Relaxed),
                UNIQUE_CORNERS.each_ref().map(|n| n.load(Relaxed)),
                VERIFIED_CORNERS_BY_MODE.each_ref().map(|n| n.load(Relaxed))
            ));
        }
        if attempts >= MAX_ATTEMPTS {
            break;
        }
    }
    ENABLED.store(false, Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_reuse_never_aliases_uv_fog_or_signed_zero() {
        let a = [0; 10];
        let mut b = a;
        b[6] = 1;
        let mut c = a;
        c[5] = 1;
        let mut d = a;
        d[0] = 0x8000_0000;
        assert_eq!(distinct_packed_vertices(&[a, a, b, a, c, d, d]), 4);
    }

    #[test]
    fn exact_end_must_fit_both_offered_allocations() {
        let q = Queue {
            vb: 0x10000,
            ve: 0x10000,
            vc: 0x10000 + 120,
            ib: 0x20000,
            ie: 0x20000,
            ic: 0x20000 + 6,
            topology: 3,
        };
        assert_eq!(q.advanced(3).map(|p| (p.ve, p.ie)), Some((q.vc, q.ic)));
        assert!(Queue { ic: q.ic - 1, ..q }.advanced(3).is_none());
        assert!(Queue { vc: q.vc - 1, ..q }.advanced(3).is_none());
        assert!(q.advanced(usize::MAX).is_none());
    }

    #[test]
    #[ignore = "requires a SHA-256-verified reference dx11z.dll in NFS5_REFERENCE_DX11"]
    fn native_staging_driver_matches_through_shadow_probe() {
        use std::{ffi::c_void, os::windows::ffi::OsStrExt};
        unsafe extern "system" {
            fn LoadLibraryW(path: *const u16) -> *mut c_void;
        }
        let path = std::env::var_os("NFS5_REFERENCE_DX11").expect("checked reference driver");
        let wide: Vec<_> = path.encode_wide().chain([0]).collect();
        let base = unsafe { LoadLibraryW(wide.as_ptr()) } as usize;
        assert_ne!(base, 0);
        unsafe { arm_driver(base + EXPORT_INIT) };
        assert_eq!(DRIVER.load(Acquire), base);
        assert!(ENABLED.load(Acquire));
        PHASE.store(1, Relaxed);
        CADENCE.store(0, Relaxed);

        let mut object = vec![0u32; 0x8b00 / 4];
        let mut vertices = [[0u32; 10]; 12];
        let mut indices = [0u16; 12];
        let vb = vertices.as_mut_ptr() as u32;
        let ib = indices.as_mut_ptr() as u32;
        object[0x180 / 4] = vb;
        object[0x184 / 4] = vb;
        object[0x188 / 4] = vb + 480;
        object[0x18c / 4] = ib;
        object[0x190 / 4] = ib;
        object[0x194 / 4] = ib + 24;
        object[0x198 / 4] = 1;
        let mut in_v = [[0u32; 8]; 3];
        let word = 0.5f32.to_bits();
        in_v[0] = [word, word, word, word, 0xfe_ff_ff_ff, 7, word, word];
        in_v[1] = in_v[0];
        in_v[2] = in_v[0];
        in_v[1][0] = 8.0f32.to_bits();
        in_v[2][1] = 9.0f32.to_bits();

        unsafe {
            mesh(
                object.as_mut_ptr().cast(),
                in_v.as_ptr().cast(),
                [2i32, 0, 1].as_ptr(),
                1,
                3,
            );
        }
        assert_eq!(ATTEMPTS.load(Relaxed), 1);
        assert_eq!(
            MATCHED[0].load(Relaxed),
            1,
            "reasons={:?}, mismatch={:?}",
            REASONS.each_ref().map(|n| n.load(Relaxed)),
            MISMATCHED.each_ref().map(|n| n.load(Relaxed))
        );
        assert_eq!(&indices[..3], &[0, 1, 2]);
        assert_eq!(&vertices[0][..8], &in_v[2]);
        assert_eq!(&vertices[1][..8], &in_v[0]);
        assert_eq!(&vertices[2][..8], &in_v[1]);
        assert_eq!(object[0x184 / 4], vb + 120, "native called once");
        assert_eq!(object[0x190 / 4], ib + 6, "native called once");
        // The real game passes the index staging area at +0xfc00 relative
        // to the vertex area. Repeat the native output through the fast path
        // using that exact shape, then verify the untouched tail and queue.
        let mut staging = vec![0u32; 0xfc00 / 4 + 3];
        staging[..24].copy_from_slice(in_v.as_flattened());
        staging[0xfc00 / 4..].copy_from_slice(&[2, 0, 1]);
        let mut fast_v = [[0xdead_beef; 10]; 12];
        let mut fast_i = [u16::MAX; 12];
        let fast_v_ptr = fast_v.as_mut_ptr() as u32;
        let fast_i_ptr = fast_i.as_mut_ptr() as u32;
        let mut fast_object = object.clone();
        fast_object[0x180 / 4] = fast_v_ptr;
        fast_object[0x184 / 4] = fast_v_ptr;
        fast_object[0x188 / 4] = fast_v_ptr + 480;
        fast_object[0x18c / 4] = fast_i_ptr;
        fast_object[0x190 / 4] = fast_i_ptr;
        fast_object[0x194 / 4] = fast_i_ptr + 24;
        let fo = fast_object.as_mut_ptr() as usize;
        let sv = staging.as_ptr() as usize;
        let si = sv + 0xfc00;
        let before = fast_object.clone();
        // Table fog remains native; a bad later corner must also reject the
        // whole call, even if the first two could be written.
        fast_object[0x88a4 / 4] = 1 << 16;
        assert!(!unsafe { try_fast_mesh(fo, sv, si, 1, 3) });
        fast_object[0x88a4 / 4] = 0;
        staging[0xfc00 / 4 + 2] = u32::MAX;
        assert!(!unsafe { try_fast_mesh(fo, sv, si, 1, 3) });
        staging[0xfc00 / 4 + 2] = 1;
        assert_eq!(fast_object, before);
        assert!(fast_v.iter().all(|v| *v == [0xdead_beef; 10]));
        assert!(fast_i.iter().all(|&i| i == u16::MAX));
        assert!(unsafe { try_fast_mesh(fo, sv, si, 1, 3) });
        assert_eq!(&fast_v[..3], &vertices[..3]);
        assert_eq!(&fast_i[..3], &indices[..3]);
        assert_eq!(fast_v[3], [0xdead_beef; 10]);
        assert_eq!(fast_i[3], u16::MAX);
        assert_eq!(fast_object[0x184 / 4], fast_v_ptr + 120);
        assert_eq!(fast_object[0x190 / 4], fast_i_ptr + 6);
        unsafe { arm_driver(base + EXPORT_INIT) };
        assert!(
            ENABLED.load(Acquire),
            "the same verified hook survives reinit"
        );
        ENABLED.store(false, Release);
        // Keep the module loaded until the isolated test process exits.
    }

    #[test]
    #[ignore = "requires a SHA-256-verified reference dx11z.dll in NFS5_REFERENCE_DX11"]
    fn native_flush_uses_independent_vertex_and_index_counts() {
        use std::{ffi::c_void, os::windows::ffi::OsStrExt};

        unsafe extern "system" {
            fn LoadLibraryW(path: *const u16) -> *mut c_void;
        }
        // Only the renderer-wide binder is bypassed in this isolated process.
        // The native flush, both mapped uploads, and its indexed draw stay real.
        unsafe extern "thiscall" fn no_bind(_: *mut u32) {}
        #[repr(C)]
        struct Mock {
            vtable: *const usize,
            vertices: [u32; 160],
            indices: [u16; 40],
            draws: [(u32, u32, i32); 3],
            n: usize,
        }
        unsafe extern "system" fn map(
            ctx: *mut Mock,
            resource: u32,
            _: u32,
            _: u32,
            _: u32,
            out: *mut [u32; 3],
        ) -> i32 {
            let ctx = unsafe { &mut *ctx };
            let ptr = if resource == 1 {
                ctx.vertices.as_mut_ptr() as u32
            } else if resource == 2 {
                ctx.indices.as_mut_ptr() as u32
            } else {
                return -1;
            };
            unsafe { out.write([ptr, 0, 0]) };
            0
        }
        unsafe extern "system" fn unmap(_: *mut Mock, _: u32, _: u32) {}
        unsafe extern "system" fn draw(ctx: *mut Mock, count: u32, start: u32, base: i32) {
            let ctx = unsafe { &mut *ctx };
            if let Some(slot) = ctx.draws.get_mut(ctx.n) {
                *slot = (count, start, base);
            }
            ctx.n += 1;
        }
        unsafe extern "system" fn topology(_: *mut Mock, _: u32) {}
        let path = std::env::var_os("NFS5_REFERENCE_DX11").expect("checked reference driver");
        let wide: Vec<_> = path.encode_wide().chain([0]).collect();
        let base = unsafe { LoadLibraryW(wide.as_ptr()) } as usize;
        assert_ne!(base, 0);
        let module = std::path::Path::new(&path).to_str().unwrap();
        assert!(reference_file(module));
        assert!(check(base + 0x6cc5, &[0x55, 0x8b, 0xec, 0x83, 0xec, 0x24]));
        unsafe { patch::redirect(base + 0x6d4b, base + 0x3788, no_bind as *const () as usize) }
            .unwrap();
        // Exercise the runtime prelude against the actual reference ABI,
        // with observations disabled and a forwarding mock context.
        unsafe {
            patch::redirect_draw_indexed(
                base + 0x6ed2,
                super::super::target_trace::draw_indexed as *const () as usize,
            )
        }
        .unwrap();
        let flush: unsafe extern "thiscall" fn(*mut u32) =
            unsafe { core::mem::transmute(base + 0x6cc5) };

        let mut vtable = [0; 25];
        vtable[0x30 / 4] = draw as *const () as usize;
        vtable[0x38 / 4] = map as *const () as usize;
        vtable[0x3c / 4] = unmap as *const () as usize;
        vtable[0x60 / 4] = topology as *const () as usize;
        let mut ctx = Mock {
            vtable: vtable.as_ptr(),
            vertices: [0; 160],
            indices: [0xffff; 40],
            draws: [(0, 0, 0); 3],
            n: 0,
        };
        let mut state = vec![0_u32; 0x8b00 / 4];
        state[0x10 / 4] = &mut ctx as *mut Mock as u32;
        state[0x28 / 4] = 1;
        state[0xe0 / 4] = 1;
        state[0xe4 / 4] = 2;
        use nfs5_custom_tracks_core::track_primitives::{Corner, IndexedGroup};
        let indices_expected = [0u16, 1, 2, 0, 2, 1, 1, 2, 3];
        let group = IndexedGroup {
            corners: (0..4)
                .map(|i| Corner {
                    position: i * 16,
                    uv: i * 8,
                    diffuse: u32::MAX,
                })
                .collect(),
            indices: indices_expected.to_vec(),
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let expanded = indices_expected.map(|k| [11 + u32::from(k); 8]);
        let mut vertices = [[0u32; 10]; 4];
        let mut indices = [0u16; 9];
        let remap = super::super::indexed_draw::CachedRemap::new(&group).unwrap();
        assert_eq!(
            remap.write_native(
                &expanded,
                &[0, 1, 2, 3, 4, 5, 6, 7, 8],
                0.0,
                false,
                0,
                (&mut vertices, &mut indices)
            ),
            Some((4, 9))
        );
        assert_eq!(indices, indices_expected);
        for (&idx, row) in indices.iter().zip(expanded) {
            assert_eq!(vertices[usize::from(idx)][..8], row);
        }
        let vb = vertices.as_ptr() as u32;
        let ib = indices.as_ptr() as u32;
        state[0x180 / 4] = vb;
        state[0x18c / 4] = ib;
        for (v, i) in [(4, 9), (3, 3), (3, 6)] {
            state[0x184 / 4] = vb + v * 40;
            state[0x190 / 4] = ib + i * 2;
            state[0x198 / 4] = 1;
            unsafe { flush(state.as_mut_ptr()) };
            assert_eq!(state[0x184 / 4], vb);
            assert_eq!(state[0x190 / 4], ib);
        }
        assert_eq!(ctx.n, 3);
        assert_eq!(ctx.draws, [(9, 0, 0), (3, 9, 4), (6, 12, 7)]);
        assert_eq!(&ctx.vertices[..40], vertices.as_flattened());
        assert_eq!(&ctx.vertices[40..70], vertices[..3].as_flattened());
        assert_eq!(&ctx.vertices[70..100], vertices[..3].as_flattened());
        assert_eq!(&ctx.indices[..9], &indices);
        assert_eq!(&ctx.indices[9..12], &indices[..3]);
        assert_eq!(&ctx.indices[12..18], &indices[..6]);
        assert_eq!(ctx.indices[18], 0xffff);
        assert_eq!(ctx.vertices[100], 0);
    }
}
