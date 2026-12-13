//! Opt-in observation at the native position and UV gather entries. Always forwards.
//! A reporter probes bounded geometry records without reading game pointers on the render thread.

use std::{
    fmt::Write,
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

use crate::{iat, log, patch};

const A_SITE: usize = 0x005B_3900;
const B_SITE: usize = 0x005B_3A2C;
static A_TARGET: AtomicU32 = AtomicU32::new(0x0044_9390);
static B_TARGET: AtomicU32 = AtomicU32::new(0x0044_9910);
static A_COUNT: AtomicU32 = AtomicU32::new(0);
static B_COUNT: AtomicU32 = AtomicU32::new(0);
static SAMPLING: AtomicU32 = AtomicU32::new(0);
// 0 = no geometry observed, 1 = stock geometry, 2 = package geometry.
static TRACK: AtomicU32 = AtomicU32::new(0);
const SAMPLE_PERIOD: u32 = 256;
const SLOTS: usize = 16;

#[repr(C)]
struct Sample {
    owner: AtomicU32,
    argument: AtomicU32,
    clip_sequence: AtomicU32,
    sequence: AtomicU32,
}

impl Sample {
    const fn empty() -> Self {
        Self {
            owner: AtomicU32::new(0),
            argument: AtomicU32::new(0),
            clip_sequence: AtomicU32::new(0),
            sequence: AtomicU32::new(0),
        }
    }
}

// The render thread writes the ring, the reporter reads it. Sequence zero
// denotes a slot being written. The fields remain opaque even when consistent.
static A_SAMPLES: [Sample; SLOTS] = [const { Sample::empty() }; SLOTS];
static B_SAMPLES: [Sample; SLOTS] = [const { Sample::empty() }; SLOTS];

macro_rules! probe {
    ($name:ident, $target:ident, $count:ident, $samples:ident) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                "pushfd",
                "cmp dword ptr [{enabled}], 0",
                "je 2f",
                "lock inc dword ptr [{count}]",
                "test dword ptr [{count}], {mask}",
                "jne 2f",
                "push eax",
                "push edx",
                "mov eax, dword ptr [{count}]",
                "mov edx, eax",
                "shr eax, {shift}",
                "and eax, {slots}",
                "imul eax, {stride}",
                "mov dword ptr [{samples} + eax + {seq_offset}], 0",
                "mov dword ptr [{samples} + eax + {owner_offset}], ecx",
                "push edx",
                "mov edx, dword ptr [esp + 20]",
                "mov dword ptr [{samples} + eax + {arg_offset}], edx",
                "mov edx, dword ptr [{clip_sequence}]",
                "mov dword ptr [{samples} + eax + {clip_offset}], edx",
                "pop edx",
                "mov dword ptr [{samples} + eax + {seq_offset}], edx",
                "pop edx",
                "pop eax",
                "2:",
                "popfd",
                "jmp dword ptr [{target}]",
                enabled = sym SAMPLING,
                count = sym $count,
                target = sym $target,
                samples = sym $samples,
                mask = const SAMPLE_PERIOD - 1,
                shift = const SAMPLE_PERIOD.trailing_zeros(),
                slots = const SLOTS - 1,
                stride = const core::mem::size_of::<Sample>(),
                seq_offset = const core::mem::offset_of!(Sample, sequence),
                owner_offset = const core::mem::offset_of!(Sample, owner),
                arg_offset = const core::mem::offset_of!(Sample, argument),
                clip_sequence = sym super::pass_trace::SEQUENCE,
                clip_offset = const core::mem::offset_of!(Sample, clip_sequence),
            );
        }
    };
}

probe!(at_a, A_TARGET, A_COUNT, A_SAMPLES);
probe!(at_b, B_TARGET, B_COUNT, B_SAMPLES);

pub(super) fn package_sampling() -> bool {
    sampling() && TRACK.load(Ordering::Relaxed) == 2
}

pub(super) fn sampling() -> bool {
    SAMPLING.load(Ordering::Relaxed) != 0
}

pub fn select_track(custom: bool) {
    if SAMPLING.load(Ordering::Relaxed) != 0 {
        TRACK.store(if custom { 2 } else { 1 }, Ordering::Relaxed);
    }
}

/// Called after the executable guard, during startup before geometry work.
pub unsafe fn install() {
    let sites = [
        (A_SITE, &A_TARGET, at_a as *const () as usize),
        (B_SITE, &B_TARGET, at_b as *const () as usize),
    ];
    let mut installed = 0;
    for (site, expected, hook) in sites {
        let result = if read_word(site) == Some(expected.load(Ordering::Relaxed)) {
            // Each verified address holds a single, aligned function pointer in .rdata.
            // Write it at startup and leave the native target in the forwarding thunk.
            unsafe { iat::write_slot(site as *mut u32, hook) }
        } else {
            Err("native callback slot no longer contains the expected function".to_owned())
        };
        match result {
            Ok(_) => installed += 1,
            Err(error) => log::warn(format!("pre-gather trace skipped {site:#010x}: {error}")),
        }
    }
    if installed == 0 {
        return;
    }
    unsafe { super::group_draw_trace::install() };
    SAMPLING.store(1, Ordering::Release);
    match thread::Builder::new()
        .name("nfs5-pregather".to_owned())
        .spawn(report)
    {
        Ok(_) => log::info(format!(
            "pre-gather geometry trace armed: {installed}/2 callbacks, observation only; original calls retained"
        )),
        Err(error) => {
            SAMPLING.store(0, Ordering::Release);
            log::warn(format!("pre-gather trace could not start: {error}"));
        }
    }
}

fn report() {
    let start = Instant::now();
    let mut groups = super::transform_trace::GroupObserver::default();
    let mut previous = (0, 0, 0);
    while start.elapsed() < Duration::from_secs(180) {
        thread::sleep(Duration::from_secs(2));
        super::transform_trace::report(&mut groups);
        super::group_draw_trace::report(&mut groups);
        super::target_trace::report_draws();
        let phase = TRACK.load(Ordering::Relaxed);
        let a = A_COUNT.load(Ordering::Relaxed);
        let b = B_COUNT.load(Ordering::Relaxed);
        if (phase, a, b) == previous {
            continue;
        }
        let name = match phase {
            2 => "package",
            1 => "stock",
            _ => "no-track",
        };
        let a_before = previous.1;
        let b_before = previous.2;
        log::info(format!(
            "pre-gather phase={name}: A={} B={} (window A={} B={}); A[{}] B[{}]",
            a,
            b,
            a.wrapping_sub(a_before),
            b.wrapping_sub(b_before),
            samples_with_records(&A_SAMPLES, a_before, phase == 2),
            samples_with_records(&B_SAMPLES, b_before, phase == 2)
        ));
        previous = (phase, a, b);
    }
    SAMPLING.store(0, Ordering::Release);
    log::info("pre-gather trace finished; native calls continue unchanged");
}

fn read_word(address: usize) -> Option<u32> {
    let mut buffer = [0; 4];
    (address >= 0x10000 && patch::read_bytes(address, &mut buffer))
        .then(|| u32::from_le_bytes(buffer))
}

fn field(address: usize, offset: usize) -> Option<usize> {
    read_word(address.checked_add(offset)?).map(|value| value as usize)
}

/// The two verified routines read this native descriptor chain before copying
/// positions or UVs. No unbounded scan, raw dereference, or write is performed.
fn block_slot(record: usize, field: impl Fn(usize, usize) -> Option<usize>) -> Option<usize> {
    let object = field(field(record, 0x28)?, 0)?;
    let table = field(field(object, 0x20)?, 8)?;
    let index = field(object, 0x1c)?;
    if index >= 0x10000 || table < 0x10000 {
        return None;
    }
    table.checked_add(index.checked_mul(8)?)
}

fn geometry_fingerprint(record: usize) -> Option<(usize, usize, [u8; 32])> {
    let slot = block_slot(record, field)?;
    let packed_len = field(slot, 0)?;
    let pointer = field(slot, 4)?;
    let mut data = [0; 32];
    (packed_len >= 32 && pointer >= 0x10000 && patch::read_bytes(pointer, &mut data))
        .then_some((slot, pointer, data))
}

#[cfg(test)]
fn samples(ring: &[Sample; SLOTS], after: u32) -> String {
    samples_with_records(ring, after, false)
}

fn samples_with_records(ring: &[Sample; SLOTS], after: u32, probe_records: bool) -> String {
    let mut result = String::new();
    let mut checked = [0; SLOTS];
    let mut count = 0;
    for sample in ring {
        let seq = sample.sequence.load(Ordering::Acquire);
        if seq == 0 || seq <= after {
            continue;
        }
        let owner = sample.owner.load(Ordering::Relaxed);
        let argument = sample.argument.load(Ordering::Relaxed);
        let clip = sample.clip_sequence.load(Ordering::Relaxed);
        if sample.sequence.load(Ordering::Acquire) == seq {
            let _ = write!(result, "{seq}:{owner:08x}/{argument:08x} ");
            if probe_records && let Some([l, t, r, b]) = super::pass_trace::lookup(clip) {
                let _ = write!(result, "clip={clip}/{l}/{t}/{r}/{b} ");
            }
            if probe_records && !checked[..count].contains(&owner) {
                checked[count] = owner;
                count += 1;
                if let Some((slot, pointer, data)) = geometry_fingerprint(owner as usize) {
                    let _ = write!(result, "g={owner:08x}/{slot:08x}/{pointer:08x}/");
                    for byte in data {
                        let _ = write!(result, "{byte:02x}");
                    }
                    if let Some((base, kind)) = iat::allocation_info(pointer) {
                        let _ = write!(result, " alloc={base:08x}/{kind:08x}");
                        if let Some((view, offset)) =
                            super::mapped_track::sample(base, pointer, data.len(), kind)
                        {
                            let _ = write!(result, " view={view}/{offset:08x}");
                        }
                    }
                    result.push(' ');
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[unsafe(naked)]
    unsafe extern "C" fn simulated_original() {
        core::arch::naked_asm!("mov eax, ecx", "xor eax, [esp + 4]", "ret 4");
    }

    #[test]
    fn sampled_route_preserves_the_original_stack_and_this_pointer() {
        let target = simulated_original as *const () as u32;
        let old = A_TARGET.swap(target, Ordering::SeqCst);
        A_COUNT.store(SAMPLE_PERIOD - 1, Ordering::Relaxed);
        SAMPLING.store(1, Ordering::SeqCst);
        let route: unsafe extern "thiscall" fn(u32, u32) -> u32 =
            unsafe { core::mem::transmute(at_a as *const ()) };
        let result = unsafe { route(0x1234, 0xabcd) };
        let sample = samples(&A_SAMPLES, 0);
        SAMPLING.store(0, Ordering::SeqCst);
        let forwarded_without_sampling = unsafe { route(0x2345, 0xbcde) };
        A_TARGET.store(old, Ordering::SeqCst);
        assert_eq!(result, 0x1234 ^ 0xabcd);
        assert_eq!(forwarded_without_sampling, 0x2345 ^ 0xbcde);
        assert_eq!(sample, "256:00001234/0000abcd ");
    }

    #[test]
    fn block_slot_requires_a_complete_bounded_descriptor_chain() {
        let read = |address, offset| match (address, offset) {
            (0x10000, 0x28) => Some(0x20000),
            (0x20000, 0) => Some(0x30000),
            (0x30000, 0x20) => Some(0x40000),
            (0x30000, 0x1c) => Some(6),
            (0x40000, 8) => Some(0x50000),
            _ => None,
        };
        assert_eq!(block_slot(0x10000, read), Some(0x50030));
        assert_eq!(block_slot(0x10001, read), None);
        assert_eq!(
            block_slot(0x10000, |a, o| if (a, o) == (0x30000, 0x1c) {
                Some(usize::MAX)
            } else {
                read(a, o)
            }),
            None
        );
    }

    #[test]
    fn sample_report_does_not_read_incomplete_or_previous_samples() {
        let ring = [const { Sample::empty() }; SLOTS];
        ring[0].owner.store(0x1234, Ordering::Relaxed);
        ring[0].argument.store(0xabcd, Ordering::Relaxed);
        assert!(samples(&ring, 0).is_empty());
        ring[0].sequence.store(256, Ordering::Release);
        assert_eq!(samples(&ring, 128), "256:00001234/0000abcd ");
        assert!(samples(&ring, 256).is_empty());
    }
}
