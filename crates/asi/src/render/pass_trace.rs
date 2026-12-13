//! Diagnostic correlation of sampled geometry with native clip calls.
//! A clip rectangle is a candidate pass marker, not camera identity.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::{log, patch};

use super::{arm, slots};

const CLIP_CALLS: [usize; 2] = [0x0053_916F, 0x0055_6CF0];
const HISTORY: usize = 256;
pub(super) static SEQUENCE: AtomicU32 = AtomicU32::new(0);

struct ClipSample {
    sequence: AtomicU32,
    coords: [AtomicU32; 4],
}

impl ClipSample {
    const fn new() -> Self {
        Self {
            sequence: AtomicU32::new(0),
            coords: [const { AtomicU32::new(0) }; 4],
        }
    }

    fn set(&self, sequence: u32, coords: [i32; 4]) {
        self.sequence.store(0, Ordering::Release);
        for (slot, value) in self.coords.iter().zip(coords) {
            slot.store(value as u32, Ordering::Relaxed);
        }
        self.sequence.store(sequence, Ordering::Release);
    }

    fn get(&self, wanted: u32) -> Option<[i32; 4]> {
        // Acquire on completion and recheck after copying the independent
        // fields so a new sample at this ring position cannot leak its rect.
        if wanted == 0 || self.sequence.load(Ordering::Acquire) != wanted {
            return None;
        }
        let coords = self
            .coords
            .each_ref()
            .map(|p| p.load(Ordering::Relaxed) as i32);
        (self.sequence.load(Ordering::Acquire) == wanted).then_some(coords)
    }
}

static CLIPS: [ClipSample; HISTORY] = [const { ClipSample::new() }; HISTORY];

pub(super) fn lookup(sequence: u32) -> Option<[i32; 4]> {
    CLIPS[sequence as usize % HISTORY].get(sequence)
}

pub(crate) unsafe fn install() {
    let mut count = 0;
    for site in CLIP_CALLS {
        match unsafe {
            patch::redirect_slot_call(
                site,
                arm::slot_call(slots::CLIP),
                clip as *const () as usize,
            )
        } {
            Ok(()) => count += 1,
            Err(error) => log::warn(format!("geometry clip trace skipped {site:#010x}: {error}")),
        }
    }
    log::info(format!("geometry clip trace armed: {count}/2 call sites"));
}

unsafe extern "system" fn clip(left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    if super::pre_gather::sampling() {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        CLIPS[sequence as usize % HISTORY].set(sequence, [left, top, right, bottom]);
    }
    // Read the same slot the original indirect call would use, including if
    // Enhanced has refilled the table since we installed the observation.
    let target = unsafe { patch::read_u32(slots::CLIP) };
    if target == 0 {
        return 0;
    }
    let native: unsafe extern "system" fn(i32, i32, i32, i32) -> i32 =
        unsafe { core::mem::transmute(target) };
    unsafe { native(left, top, right, bottom) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_current_complete_sequence_returns_its_rectangle() {
        let entry = ClipSample::new();
        assert_eq!(entry.get(0), None);
        let a = [0, 0, 640, 480];
        entry.set(10, a);
        assert_eq!(entry.get(10), Some(a));
        assert_eq!(entry.get(11), None);
        let b = [-2, 0, 340, 144];
        entry.set(266, b);
        assert_eq!(entry.get(10), None);
        assert_eq!(entry.get(266), Some(b));
    }
}
