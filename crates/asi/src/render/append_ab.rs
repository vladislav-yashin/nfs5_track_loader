//! Opt-in paired measurement at the verified DXGI Present call in dx11z.
//! Measures successful submission cadence, not displayed-frame latency.

use core::ffi::c_void;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::*},
    },
    time::{Duration, Instant},
};

use crate::{log, patch};

pub(super) const PRESENT_RVA: usize = 0x8910;
const WARMUP: Duration = Duration::from_secs(4);
const WINDOW: Duration = Duration::from_secs(5);
const WINDOWS: u32 = 12;
const MAX_INTERVALS: usize = 4096;
const TEST_FLAG: u32 = 1;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static FAST_WINDOW: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<Cycle>> = Mutex::new(None);
static DONE: Mutex<Vec<Window>> = Mutex::new(Vec::new());

type Present = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;

pub(super) fn fast_window() -> bool {
    ACTIVE.load(Acquire) && FAST_WINDOW.load(Relaxed)
}

pub(super) unsafe fn install(base: usize) -> bool {
    match unsafe { patch::redirect_present_call(base + PRESENT_RVA, present as *const () as usize) }
    {
        Ok(()) => {
            ACTIVE.store(true, Release);
            log::info("native append paired benchmark: stock then fast, after four-second warmup");
            true
        }
        Err(error) => {
            log::warn(format!(
                "native append paired benchmark unavailable: {error}"
            ));
            false
        }
    }
}

#[derive(Default)]
struct Window {
    id: u32,
    times: Vec<Duration>,
}

struct Cycle {
    chain: usize,
    phase: u32,
    start: Instant,
    last: Option<Instant>,
    open: Option<Window>,
}

impl Cycle {
    fn new(chain: usize, phase: u32, time: Instant) -> Self {
        Self {
            chain,
            phase,
            start: time,
            last: None,
            open: None,
        }
    }

    fn observe(&mut self, now: Instant) -> (bool, Option<Window>) {
        let since = now.saturating_duration_since(self.start);
        if since < WARMUP {
            self.last = None;
            return (false, None);
        }
        let number =
            ((since - WARMUP).as_millis() / WINDOW.as_millis()).min(u128::from(WINDOWS)) as u32;
        let fast = number < WINDOWS && number % 2 == 1;
        if self.open.as_ref().is_none_or(|w| w.id != number) {
            let finished = self.open.take();
            if number < WINDOWS {
                self.open = Some(Window {
                    id: number,
                    times: Vec::new(),
                });
            }
            // The interval crossing the switch belongs to neither arm.
            self.last = Some(now);
            return (fast, finished);
        }
        if let Some(window) = self.open.as_mut()
            && let Some(previous) = self.last.replace(now)
            && window.times.len() < MAX_INTERVALS
            && now > previous
        {
            window.times.push(now - previous);
        }
        (fast, None)
    }
}

fn observe(chain: usize, phase: u32, now: Instant) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let mut slot = match STATE.try_lock() {
        Ok(state) => state,
        Err(_) => return,
    };
    if phase & 1 == 0 {
        FAST_WINDOW.store(false, Relaxed);
        *slot = None;
        return;
    }
    if slot
        .as_ref()
        .is_none_or(|s| s.phase != phase || s.chain != chain)
    {
        *slot = Some(Cycle::new(chain, phase, now));
    }
    let (enable, done) = slot.as_mut().expect("cycle initialized").observe(now);
    FAST_WINDOW.store(enable, Relaxed);
    if let Some(window) = done
        && let Ok(mut windows) = DONE.try_lock()
        && windows.len() < WINDOWS as usize
    {
        windows.push(window);
    }
}

unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(error: u32);
}

unsafe extern "system" fn present(this: *mut c_void, interval: u32, flags: u32) -> i32 {
    let vtable = unsafe { *this.cast::<*const usize>() };
    let native: Present = unsafe { core::mem::transmute(*vtable.add(8)) };
    let result = unsafe { native(this, interval, flags) };
    if result == 0 && flags & TEST_FLAG == 0 {
        let error = unsafe { GetLastError() };
        observe(this as usize, super::append_shadow::phase(), Instant::now());
        unsafe {
            SetLastError(error);
        }
    }
    result
}

pub(super) fn report() {
    let mut data = match DONE.lock() {
        Ok(mut s) => core::mem::take(&mut *s),
        Err(_) => return,
    };
    for slot in &mut data {
        if slot.times.is_empty() {
            continue;
        }
        let total = slot.times.iter().sum::<Duration>();
        slot.times.sort_unstable();
        let n = slot.times.len();
        let p95 = slot.times[(n * 95).div_ceil(100) - 1];
        log::info(format!(
            "native append paired benchmark: window={} mode={} intervals={n} fps_mean={:.2} p95_ms={:.2}",
            slot.id,
            if slot.id % 2 == 0 { "stock" } else { "fast" },
            n as f64 / total.as_secs_f64(),
            p95.as_secs_f64() * 1000.0
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discards_switch_interval_and_labels_windows() {
        let at = Instant::now();
        let mut c = Cycle::new(1, 1, at);
        let t = |ms| at + Duration::from_millis(ms);
        assert!(!c.observe(t(3999)).0);
        assert!(!c.observe(t(4000)).0);
        c.observe(t(4050));
        c.observe(t(4080));
        let (move_fast, done) = c.observe(t(9001));
        assert!(move_fast);
        let done = done.unwrap();
        assert_eq!(done.id, 0);
        assert_eq!(
            done.times,
            [Duration::from_millis(50), Duration::from_millis(30)]
        );
        c.observe(t(9050));
        let (stock, done) = c.observe(t(14001));
        assert!(!stock);
        let done = done.unwrap();
        assert_eq!(done.id, 1);
        assert_eq!(done.times, [Duration::from_millis(49)]);
    }

    #[test]
    fn present_forwards_the_native_arguments_and_hresult() {
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static SEEN: AtomicU32 = AtomicU32::new(0);
        unsafe extern "system" fn native(this: *mut c_void, interval: u32, flags: u32) -> i32 {
            assert!(!this.is_null());
            SEEN.store((interval << 8) | flags, Relaxed);
            -17
        }
        let mut vtable = [0usize; 9];
        vtable[8] = native as *const () as usize;
        let mut object = vtable.as_ptr();
        assert_eq!(
            unsafe { present((&mut object as *mut *const usize).cast(), 2, 0x40) },
            -17
        );
        assert_eq!(SEEN.load(Relaxed), 0x240);
    }
}
