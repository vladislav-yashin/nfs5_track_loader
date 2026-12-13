//! Opt-in CPU wall-time attribution of the verified native mesh paths.
//! The parent calls contain their corresponding draw call. This is not GPU
//! time, and uninstrumented calls (including material state) are not assigned
//! to the draw timing. No native operation is skipped.

use core::ffi::c_void;
use std::{
    cell::Cell,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{log, patch};

type Draw = unsafe extern "system" fn(i32, *const u8, *const i32);
type Flip = unsafe extern "system" fn() -> i32;
const DRAW_SLOT: usize = 0x006B_D9AC;
const STRIP_SLOT: usize = 0x006B_D99C;
const FAMILIES: usize = 6;
const FLIP_SITES: [usize; 6] = [
    0x004A_53AF,
    0x004B_0E26,
    0x004D_C7BF,
    0x004D_D55F,
    0x004D_D6B6,
    0x004D_D9CC,
];
const FLIP_SLOT: usize = 0x006B_D948;
const MAX_PENDING: usize = 8192;
const REPORT_INTERVAL: Duration = Duration::from_secs(2);
const PROFILE_DURATION: Duration = Duration::from_secs(180);
static ACTIVE: AtomicBool = AtomicBool::new(false);
// Generation and phase change together, so samples spanning a switch are discarded.
static TRACK: AtomicU32 = AtomicU32::new(0);
static FLIPS: [AtomicU32; FLIP_SITES.len()] = [const { AtomicU32::new(0) }; FLIP_SITES.len()];
static OBSERVERS: AtomicU32 = AtomicU32::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);
static DRAW_CALLS: [AtomicU32; FAMILIES] = [const { AtomicU32::new(0) }; FAMILIES];
static PENDING: Mutex<Vec<Sample>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Default)]
struct DrawTime {
    calls: u32,
    duration: Duration,
    family: usize,
}

#[derive(Clone, Copy)]
struct Sample {
    generation: u32,
    family: usize,
    elapsed: Duration,
    draw: DrawTime,
}

thread_local! {
    static DRAW_TIME: Cell<Option<DrawTime>> = const { Cell::new(None) };
    static SEQUENCE: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(error: u32);
}

pub(crate) fn select_track(custom: bool) {
    if ACTIVE.load(Relaxed) {
        let mut current = TRACK.load(Relaxed);
        loop {
            let next = (current.wrapping_add(2) & !1) | u32::from(custom);
            match TRACK.compare_exchange_weak(current, next, Relaxed, Relaxed) {
                Ok(_) => break,
                Err(latest) => current = latest,
            }
        }
    }
}

/// One pseudo-random sample per 64 calls in expectation. Unlike sampling
/// every 64th call, this avoids repeatedly choosing one fixed frame phase.
fn sample_index(mut seq: u32) -> bool {
    seq ^= seq >> 16;
    seq = seq.wrapping_mul(0x7feb_352d);
    seq ^= seq >> 15;
    seq = seq.wrapping_mul(0x846c_a68b);
    (seq ^ (seq >> 16)) & 63 == 0
}

fn start_timing(family: usize) -> Option<u32> {
    let generation = TRACK.load(Relaxed);
    if generation & 1 == 0 || !ACTIVE.load(Relaxed) {
        return None;
    }
    SEQUENCE.with(|sequence| {
        let next = sequence.get().wrapping_add(1);
        sequence.set(next);
        if !sample_index(next) {
            return None;
        }
        DRAW_TIME.with(|timing| {
            if timing.get().is_some() {
                return None;
            }
            timing.set(Some(DrawTime {
                family,
                ..DrawTime::default()
            }));
            OBSERVERS.fetch_add(1, Relaxed);
            Some(generation)
        })
    })
}

fn finish_timing(generation: u32, family: usize, elapsed: Duration) {
    let draw = DRAW_TIME.with(Cell::take).unwrap_or_default();
    OBSERVERS.fetch_sub(1, Relaxed);
    if generation != TRACK.load(Relaxed) || draw.duration > elapsed {
        DROPPED.fetch_add(1, Relaxed);
        return;
    }
    if let Ok(mut pending) = PENDING.try_lock()
        && pending.len() < MAX_PENDING
    {
        pending.push(Sample {
            generation,
            family,
            elapsed,
            draw,
        });
        return;
    }
    DROPPED.fetch_add(1, Relaxed);
}

#[inline]
fn profile<R>(family: usize, native: impl FnOnce() -> R) -> R {
    let before = unsafe { GetLastError() };
    let Some(generation) = start_timing(family) else {
        unsafe { SetLastError(before) };
        return native();
    };
    let start = Instant::now();
    unsafe { SetLastError(before) };
    let ret = native();
    let after = unsafe { GetLastError() };
    finish_timing(generation, family, start.elapsed());
    unsafe { SetLastError(after) };
    ret
}

macro_rules! path {
    ($name:ident, $address:expr, $family:expr, $($arg:ident),+) => {
        unsafe extern "thiscall" fn $name(this: *mut c_void, $($arg: u32),+) {
            let native: unsafe extern "thiscall" fn(*mut c_void, $(path!(@ty $arg)),+) =
                unsafe { core::mem::transmute($address as usize) };
            profile($family, || unsafe { native(this, $($arg),+) })
        }
    };
    (@ty $arg:ident) => { u32 };
}

path!(parent_a, 0x0054_5AD0, 0, a, b, c, d, e, f);
path!(parent_b, 0x0054_6E50, 1, a, b, c, d, e, f, g, h);
path!(parent_c, 0x0054_0CE0, 2, a, b, c, d, e, f);
path!(parent_d, 0x0054_2330, 3, a, b, c, d, e, f, g, h);
path!(parent_e, 0x0054_3AE0, 4, a, b, c, d, e, f);
path!(parent_f, 0x0054_4A20, 5, a, b, c, d, e, f, g, h);

#[inline]
fn profile_draw<R>(family: usize, native: impl FnOnce() -> R) -> R {
    if OBSERVERS.load(Relaxed) == 0 {
        return native();
    }
    let before = unsafe { GetLastError() };
    if !DRAW_TIME.with(|t| t.get().is_some_and(|s| s.family == family)) {
        unsafe { SetLastError(before) };
        return native();
    }
    let start = Instant::now();
    unsafe { SetLastError(before) };
    let ret = native();
    let after = unsafe { GetLastError() };
    let duration = start.elapsed();
    DRAW_TIME.with(|timing| {
        if let Some(mut stats) = timing.get() {
            stats.calls = stats.calls.saturating_add(1);
            stats.duration += duration;
            timing.set(Some(stats));
        }
    });
    unsafe { SetLastError(after) };
    ret
}

macro_rules! draw {
    ($name:ident, $family:expr, $slot:expr) => {
        unsafe extern "system" fn $name(n: i32, v: *const u8, i: *const i32) {
            // Call the live slot, including Enhanced/compatibility thunks.
            let native: Draw = unsafe { core::mem::transmute(patch::read_u32($slot) as usize) };
            if ACTIVE.load(Relaxed) && TRACK.load(Relaxed) & 1 != 0 {
                DRAW_CALLS[$family].fetch_add(1, Relaxed);
            }
            profile_draw($family, || unsafe { native(n, v, i) })
        }
    };
}
draw!(draw_a, 0, DRAW_SLOT);
draw!(draw_b, 1, DRAW_SLOT);
draw!(draw_c, 2, DRAW_SLOT);
draw!(strip_c, 2, STRIP_SLOT);
draw!(draw_d, 3, DRAW_SLOT);
draw!(strip_d, 3, STRIP_SLOT);
draw!(draw_e, 4, DRAW_SLOT);
draw!(draw_f, 5, DRAW_SLOT);

unsafe extern "system" fn flip<const SITE: usize>() -> i32 {
    let native: Flip = unsafe { core::mem::transmute(patch::read_u32(FLIP_SLOT) as usize) };
    let ret = unsafe { native() };
    if ACTIVE.load(Relaxed) && TRACK.load(Relaxed) & 1 != 0 {
        FLIPS[SITE].fetch_add(1, Relaxed);
    }
    ret
}

fn slot_instruction(slot: usize) -> [u8; 6] {
    let [a, b, c, d] = (slot as u32).to_le_bytes();
    [0xff, 0x15, a, b, c, d]
}

pub(crate) unsafe fn install() {
    // All native mesh and strip anchors must match before writing. Each
    // hook still forwards if a later protection change fails.
    let parents = [
        (0x0053_F72F, 0x0054_5AD0, parent_a as *const () as usize),
        (0x0053_F90D, 0x0054_6E50, parent_b as *const () as usize),
        (0x0053_F6CF, 0x0054_0CE0, parent_c as *const () as usize),
        (0x0053_F961, 0x0054_2330, parent_d as *const () as usize),
        (0x0053_F70F, 0x0054_3AE0, parent_e as *const () as usize),
        (0x0053_F937, 0x0054_4A20, parent_f as *const () as usize),
    ];
    let slots = [
        (0x0054_6E17, DRAW_SLOT, draw_a as *const () as usize),
        (0x0054_8372, DRAW_SLOT, draw_b as *const () as usize),
        (0x0054_2304, DRAW_SLOT, draw_c as *const () as usize),
        (0x0054_22F5, STRIP_SLOT, strip_c as *const () as usize),
        (0x0054_3AC2, DRAW_SLOT, draw_d as *const () as usize),
        (0x0054_3AB3, STRIP_SLOT, strip_d as *const () as usize),
        (0x0054_49FA, DRAW_SLOT, draw_e as *const () as usize),
        (0x0054_5AAB, DRAW_SLOT, draw_f as *const () as usize),
    ];
    if !parents.iter().all(|&(site, target, _)| {
        let mut bytes = [0; 5];
        let displacement = (target as i64 - site as i64 - 5) as i32;
        patch::read_bytes(site, &mut bytes)
            && bytes[0] == 0xe8
            && bytes[1..] == displacement.to_le_bytes()
    }) || !slots.iter().all(|&(site, slot, _)| {
        let mut bytes = [0; 6];
        patch::read_bytes(site, &mut bytes) && bytes == slot_instruction(slot)
    }) {
        log::warn("native mesh profile not armed: one or more geometry call sites differ");
        return;
    }
    for (site, slot, hook) in slots {
        if let Err(error) = unsafe { patch::redirect_slot_call(site, slot_instruction(slot), hook) }
        {
            log::warn(format!("native mesh profile disabled: {error}"));
            return;
        }
    }
    for (site, entry, hook) in parents {
        if let Err(error) = unsafe { patch::redirect(site, entry, hook) } {
            log::warn(format!("native mesh profile disabled: {error}"));
            return;
        }
    }
    let flips = [
        flip::<0> as *const () as usize,
        flip::<1> as *const () as usize,
        flip::<2> as *const () as usize,
        flip::<3> as *const () as usize,
        flip::<4> as *const () as usize,
        flip::<5> as *const () as usize,
    ];
    let mut flips_armed = 0;
    for (site, hook) in FLIP_SITES.into_iter().zip(flips) {
        match unsafe { patch::redirect_slot_call(site, slot_instruction(FLIP_SLOT), hook) } {
            Ok(()) => flips_armed += 1,
            Err(error) => log::warn(format!(
                "native mesh profile skipped flip at {site:#010x}: {error}"
            )),
        }
    }
    ACTIVE.store(true, Relaxed);
    if let Err(error) = thread::Builder::new()
        .name("nfs5-mesh-profile".into())
        .spawn(report)
    {
        ACTIVE.store(false, Relaxed);
        log::warn(format!("native mesh profile disabled: {error}"));
        return;
    }
    log::info(format!(
        "native mesh profile armed: 14/14 geometry sites, {flips_armed}/6 flip sites; native draw unchanged; sample rate ~1/64"
    ));
}

fn report() {
    let start = Instant::now();
    while start.elapsed() < PROFILE_DURATION {
        thread::sleep(REPORT_INTERVAL);
        let elapsed = start.elapsed();
        let flip_sites = FLIPS.each_ref().map(|n| n.swap(0, Relaxed));
        let flips = flip_sites.into_iter().sum::<u32>();
        let dropped = DROPPED.swap(0, Relaxed);
        let draw_calls = DRAW_CALLS.each_ref().map(|n| n.swap(0, Relaxed));
        let samples = if let Ok(mut pending) = PENDING.lock() {
            core::mem::take(&mut *pending)
        } else {
            break;
        };
        if samples.is_empty() && flips == 0 && draw_calls == [0; FAMILIES] {
            continue;
        }
        let current = TRACK.load(Relaxed);
        log::info(format!(
            "native mesh profile: session_ms={} generation={} package_pageflips={} dropped={} flip_sites={flip_sites:?}",
            elapsed.as_millis(),
            current >> 1,
            flips,
            dropped
        ));
        for (family, exact_draws) in draw_calls.into_iter().enumerate() {
            let (n, draws, with_draw, total, draw) = summarize(
                samples
                    .iter()
                    .filter(|s| s.family == family && s.generation == current),
            );
            if n > 0 || exact_draws > 0 {
                log::info(format!(
                    "native mesh profile: family={family} samples={n} with_draw={with_draw} draws={draws} parent_us={} draw_us={} outside_draw_us={} exact_draw_calls={exact_draws}",
                    total.as_micros(),
                    draw.as_micros(),
                    (total - draw).as_micros()
                ));
            }
        }
    }
    ACTIVE.store(false, Relaxed);
}

fn summarize<'a>(
    samples: impl Iterator<Item = &'a Sample>,
) -> (usize, u64, usize, Duration, Duration) {
    samples.fold((0, 0, 0, Duration::ZERO, Duration::ZERO), |acc, s| {
        (
            acc.0 + 1,
            acc.1 + u64::from(s.draw.calls),
            acc.2 + usize::from(s.draw.calls > 0),
            acc.3 + s.elapsed,
            acc.4 + s.draw.duration,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_schedule_is_broad_and_not_a_fixed_modulo() {
        let hits: Vec<_> = (1..=64_000).filter(|&x| sample_index(x)).collect();
        assert!((870..1130).contains(&hits.len()));
        assert!(hits.windows(2).any(|x| (x[1] - x[0]) % 64 != 0));
    }

    #[test]
    fn draw_measurement_preserves_result_error_and_family() {
        DRAW_TIME.with(|t| {
            t.set(Some(DrawTime {
                family: 1,
                ..DrawTime::default()
            }))
        });
        unsafe { SetLastError(42) };
        OBSERVERS.fetch_add(1, Relaxed);
        let draw = || {
            assert_eq!(unsafe { GetLastError() }, 42);
            unsafe { SetLastError(15) };
            123
        };
        assert_eq!(profile_draw(0, draw), 123);
        assert_eq!(DRAW_TIME.with(Cell::get).unwrap().calls, 0);
        unsafe { SetLastError(42) };
        assert_eq!(profile_draw(1, draw), 123);
        assert_eq!(unsafe { GetLastError() }, 15);
        assert_eq!(DRAW_TIME.with(Cell::take).unwrap().calls, 1);
        OBSERVERS.fetch_sub(1, Relaxed);
    }

    #[test]
    fn aggregation_keeps_rejected_calls_in_the_parent_total() {
        let zero = Duration::ZERO;
        let us = Duration::from_micros;
        let samples = [
            Sample {
                generation: 1,
                family: 0,
                elapsed: us(20),
                draw: DrawTime::default(),
            },
            Sample {
                generation: 1,
                family: 0,
                elapsed: us(80),
                draw: DrawTime {
                    family: 0,
                    calls: 1,
                    duration: us(30),
                },
            },
        ];
        assert_eq!(summarize(samples.iter()), (2, 1, 1, us(100), us(30)));
        assert_eq!(summarize(std::iter::empty()), (0, 0, 0, zero, zero));
    }
}
