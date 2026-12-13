//! A drop-in candidate for the native straight-through screen projection.
//! Keep the affine operation order and the three f32 stores. This module
//! owns neither the game scratch buffer nor any render state.

use core::arch::x86::*;

#[derive(Clone, Copy)]
pub(super) enum Precision {
    Single,
    Double,
}

impl Precision {
    // Match rounding and the denormal behavior, and don't introduce
    // unmasked SSE traps. Extended precision must keep the original.
    pub(super) fn verified(x87: u16, mxcsr: u32) -> Option<Self> {
        if x87 & 0x0c3f != 0x003f || mxcsr & 0xffc0 != 0x1f80 {
            return None;
        }
        match x87 & 0x0300 {
            0 => Some(Self::Single),
            0x0200 => Some(Self::Double),
            _ => None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Vertex {
    pub screen: [f32; 4],
    pub other: [u32; 4],
}

#[derive(Clone, Copy)]
pub(super) struct Coefficients {
    pub scale: [f32; 3],
    pub center: [f32; 3],
    pub depth_bias: f32,
}

impl Coefficients {
    pub(super) fn valid(self) -> bool {
        self.scale
            .into_iter()
            .chain(self.center)
            .chain([self.depth_bias])
            .all(|v| v.is_finite() && v.abs() < 65_536.0)
    }
}

// Slow arithmetic for a rare vertex outside the SIMD envelope. Keep
// each operation in x87 at the live control-word precision.
fn project_x87(vertex: &mut Vertex, c: &Coefficients) {
    use core::arch::asm;
    let w = &vertex.screen[3] as *const f32;
    for k in 0..3 {
        let q = &mut vertex.screen[k] as *mut f32;
        let scale = &c.scale[k] as *const f32;
        let center = &c.center[k] as *const f32;
        unsafe {
            if k == 2 {
                asm!("fld dword ptr [{q}]", "fmul dword ptr [{s}]", "fadd dword ptr [{c}]", "fmul dword ptr [{w}]", "fadd dword ptr [{bias}]", "fstp dword ptr [{q}]",
                    q=in(reg)q, s=in(reg)scale, w=in(reg)w, c=in(reg)center, bias=in(reg)&c.depth_bias,
                    options(nostack, preserves_flags));
            } else {
                asm!("fld dword ptr [{q}]", "fmul dword ptr [{s}]", "fmul dword ptr [{w}]", "fadd dword ptr [{c}]", "fstp dword ptr [{q}]",
                    q=in(reg)q, s=in(reg)scale, w=in(reg)w, c=in(reg)center,
                    options(nostack, preserves_flags));
            }
        }
    }
}

/// Caller must verify compatible FP environment and coefficients, and use
/// only vertices for the native no-clip branch. Adjacent words
/// (reciprocal W, UV and color) are written back bit-identically or untouched.
/// CPU must support SSE2.
#[target_feature(enable = "sse2")]
pub(super) unsafe fn project(vertices: &mut [Vertex], c: Coefficients, mode: Precision) {
    let preserve = _mm_castsi128_ps(_mm_set_epi32(-1, 0, 0, 0));
    let magnitude = _mm_castsi128_ps(_mm_set1_epi32(0x7fff_ffff));
    match mode {
        Precision::Single => {
            let scale = _mm_setr_ps(c.scale[0], c.scale[1], c.scale[2], 0.0);
            let z_center = _mm_setr_ps(0.0, 0.0, c.center[2], 0.0);
            let offset = _mm_setr_ps(c.center[0], c.center[1], c.depth_bias, 0.0);
            // The original adds center Z to scaled eye Z before applying
            // reciprocal W. XY receive their offsets afterwards.
            let z_lane = _mm_castsi128_ps(_mm_set_epi32(0, -1, 0, 0));
            for v in vertices {
                let ptr = v.screen.as_mut_ptr();
                let a = unsafe { _mm_loadu_ps(ptr) };
                let m = _mm_and_ps(a, magnitude);
                let safe_low = _mm_or_ps(
                    _mm_cmpeq_ps(m, _mm_setzero_ps()),
                    _mm_cmpge_ps(m, _mm_set1_ps(f32::from_bits(0x3580_0000))),
                );
                let safe = _mm_and_ps(
                    safe_low,
                    _mm_cmple_ps(m, _mm_set1_ps(f32::from_bits(0x4980_0000))),
                );
                if _mm_movemask_ps(safe) != 0b1111 {
                    project_x87(v, &c);
                    continue;
                }
                let w = _mm_shuffle_ps::<255>(a, a);
                let scaled = _mm_mul_ps(a, scale);
                let z = _mm_add_ps(_mm_and_ps(scaled, z_lane), z_center);
                let pre_divide = _mm_or_ps(_mm_andnot_ps(z_lane, scaled), _mm_and_ps(z_lane, z));
                let xyz = _mm_add_ps(_mm_mul_ps(pre_divide, w), offset);
                unsafe {
                    _mm_storeu_ps(
                        ptr,
                        _mm_or_ps(_mm_andnot_ps(preserve, xyz), _mm_and_ps(preserve, a)),
                    )
                };
            }
        }
        Precision::Double => {
            let scale_xy = _mm_setr_pd(f64::from(c.scale[0]), f64::from(c.scale[1]));
            let center_xy = _mm_setr_pd(f64::from(c.center[0]), f64::from(c.center[1]));
            let scale_z = _mm_set_sd(f64::from(c.scale[2]));
            let center_z = _mm_set_sd(f64::from(c.center[2]));
            let bias_z = _mm_set_sd(f64::from(c.depth_bias));
            for v in vertices {
                let ptr = v.screen.as_mut_ptr();
                let a = unsafe { _mm_loadu_ps(ptr) };
                let finite = _mm_cmple_ps(_mm_and_ps(a, magnitude), _mm_set1_ps(f32::MAX));
                if _mm_movemask_ps(finite) != 0b1111 {
                    project_x87(v, &c);
                    continue;
                }
                let w = _mm_set1_pd(f64::from(v.screen[3]));
                let xy = _mm_add_pd(
                    _mm_mul_pd(_mm_mul_pd(_mm_cvtps_pd(a), scale_xy), w),
                    center_xy,
                );
                let z = _mm_set_sd(f64::from(v.screen[2]));
                let z = _mm_add_sd(
                    _mm_mul_sd(_mm_add_sd(_mm_mul_sd(z, scale_z), center_z), w),
                    bias_z,
                );
                let xy = _mm_cvtpd_ps(xy);
                let xyz = _mm_movelh_ps(xy, _mm_cvtpd_ps(z));
                unsafe {
                    _mm_storeu_ps(
                        ptr,
                        _mm_or_ps(_mm_andnot_ps(preserve, xyz), _mm_and_ps(preserve, a)),
                    )
                };
            }
        }
    }
}

/// The original x87's exponent has more range than its mantissa mode
/// suggests. Single-precision SIMD is allowed only in this conservative
/// envelope, which bounds all products away from overflow and underflow.
fn single_safe(v: f32) -> bool {
    let magnitude = v.to_bits() & 0x7fff_ffff;
    magnitude == 0 || (0x3580_0000..=0x4980_0000).contains(&magnitude)
}

fn can_project(c: Coefficients, mode: Precision) -> bool {
    c.valid()
        && (matches!(mode, Precision::Double)
            || c.scale
                .into_iter()
                .chain(c.center)
                .chain([c.depth_bias])
                .all(single_safe))
}

const ENTRY: usize = 0x0054_4599;
const LOOP: usize = 0x0054_45A0;
const TAIL: usize = 0x0054_45F8;
static NATIVE_CONTINUATION: usize = LOOP;
static PROJECTED_CONTINUATION: usize = TAIL;
static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PACKAGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ACCEPTED_MODES: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static REFUSED_MODES: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static UNSUPPORTED_MODE_NOTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Native staging splice. The complete original entry instruction is
/// replayed on either path. Both continuations keep the original caller's
/// stack, x87 stack depth and nonvolatile registers.
#[unsafe(naked)]
unsafe extern "C" fn splice() {
    core::arch::naked_asm!(
        "pushfd",
        "pushad",
        "mov eax, esp",
        "and esp, -16",
        "sub esp, 4",
        "push eax",
        "push ebx",
        "push ebp",
        "call {try_projection}",
        "mov edx, [esp+8]",
        "mov esp, edx",
        "test eax, eax",
        "jz 2f",
        "popad",
        "popfd",
        "mov dword ptr [ebp-0x20], 0x20",
        "jmp dword ptr [{tail}]",
        "2:",
        "popad",
        "popfd",
        "mov dword ptr [ebp-0x20], 0x20",
        "jmp dword ptr [{native}]",
        try_projection = sym try_projection,
        tail = sym PROJECTED_CONTINUATION,
        native = sym NATIVE_CONTINUATION,
    );
}

// Install only from InitializeASI on the verified executable. Start in the
// native path if any of the adjacent control-flow anchors changed.
pub(crate) unsafe fn install() {
    use crate::{log, patch};
    if !std::is_x86_feature_detected!("sse2") {
        log::info("native projection SIMD unavailable: SSE2 missing");
        return;
    }
    let mut loop_bytes = [0; 11];
    let mut tail_bytes = [0; 10];
    if !patch::read_bytes(LOOP, &mut loop_bytes)
        || loop_bytes
            != [
                0x8b, 0x4d, 0x14, 0x8b, 0x75, 0x08, 0x83, 0xe9, 0x01, 0x78, 0x4d,
            ]
        || !patch::read_bytes(TAIL, &mut tail_bytes)
        || tail_bytes != [0xf7, 0x45, 0x18, 0, 0, 2, 0, 0x74, 0x14, 0x8b]
    {
        log::warn("native projection SIMD unavailable: native boundaries changed");
        return;
    }
    match unsafe { patch::redirect_projection(ENTRY, splice as *const () as usize) } {
        Ok(()) => {
            INSTALLED.store(true, std::sync::atomic::Ordering::Release);
            log::info("native projection SIMD armed; unverified inputs stay native");
        }
        Err(msg) => log::warn(msg),
    }
}

pub(crate) fn select_track(custom: bool) {
    use std::sync::atomic::Ordering;
    if INSTALLED.load(Ordering::Acquire) {
        PACKAGE.store(custom, Ordering::Release);
    }
}

unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(error: u32);
}

/// Decode only the native frame associated with the verified splice.
unsafe fn staging(frame: *const u8, owner: usize) -> Option<(usize, usize, Coefficients)> {
    let word = |offset: isize| unsafe { *frame.offset(offset).cast::<u32>() };
    if word(0x18) != 0x148 {
        return None;
    }
    let count = word(0x14) as usize;
    let base = word(0x08) as usize;
    if !(3..=2016).contains(&count)
        || !count.is_multiple_of(3)
        || owner == 0
        || owner.checked_add(0x434) != Some(base)
    {
        return None;
    }
    let c = Coefficients {
        scale: [-0x34, -0x30, -0x2c].map(|off| f32::from_bits(word(off))),
        center: [-0x44, -0x40, -0x3c].map(|off| f32::from_bits(word(off))),
        depth_bias: f32::from_bits(word(-0x28)),
    };
    Some((base, count, c))
}

fn note(message: String) {
    let saved = unsafe { GetLastError() };
    crate::log::info(message);
    unsafe { SetLastError(saved) };
}

fn audited(vertices: &[Vertex], c: Coefficients, mode: Precision) -> bool {
    let mut baseline = vertices.to_vec();
    let mut candidate = vertices.to_vec();
    for v in &mut baseline {
        project_x87(v, &c);
    }
    unsafe { project(&mut candidate, c, mode) };
    baseline.iter().zip(&candidate).all(|(a, b)| {
        a.screen.map(f32::to_bits) == b.screen.map(f32::to_bits) && a.other == b.other
    })
}

unsafe extern "C" fn try_projection(frame: *const u8, owner: usize) -> u32 {
    use core::arch::asm;
    use std::sync::atomic::Ordering;
    if !PACKAGE.load(Ordering::Acquire) {
        return 0;
    }
    let Some((base, count, c)) = (unsafe { staging(frame, owner) }) else {
        return 0;
    };
    let (mut control, mut mxcsr) = (0u16, 0u32);
    unsafe {
        asm!("fnstcw word ptr [{}]", in(reg)&mut control, options(nostack, preserves_flags));
        asm!("stmxcsr dword ptr [{}]", in(reg)&mut mxcsr, options(nostack, preserves_flags));
    }
    let Some(mode) = Precision::verified(control, mxcsr) else {
        if !UNSUPPORTED_MODE_NOTED.swap(true, Ordering::Relaxed) {
            note(format!(
                "native projection SIMD kept original FP mode: x87={control:#06x} sse={mxcsr:#010x}"
            ));
        }
        return 0;
    };
    let bit = match mode {
        Precision::Single => 1,
        Precision::Double => 2,
    };
    if REFUSED_MODES.load(Ordering::Relaxed) & bit != 0 || !can_project(c, mode) {
        return 0;
    }
    let vertices = unsafe { core::slice::from_raw_parts_mut(base as *mut Vertex, count) };
    if ACCEPTED_MODES.load(Ordering::Relaxed) & bit == 0 {
        // Audit a real scratch block before modifying it. In case of any
        // disagreement, this precision mode does not change this session.
        let error = unsafe { GetLastError() };
        let agrees = audited(vertices, c, mode);
        unsafe { SetLastError(error) };
        if !agrees {
            REFUSED_MODES.fetch_or(bit, Ordering::Relaxed);
            note(format!(
                "native projection SIMD witness differs: x87={control:#06x}; kept original loop"
            ));
            return 0;
        }
        ACCEPTED_MODES.fetch_or(bit, Ordering::Relaxed);
        note(format!(
            "native projection SIMD first applied: count={count} fp={control:#06x}"
        ));
    }
    unsafe { project(vertices, c, mode) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{hint::black_box, time::Instant};

    fn vertices() -> Vec<Vertex> {
        let mut seed = 0x1839_4291u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 16_777_216.0
        };
        (0..4096)
            .map(|i| Vertex {
                screen: [
                    (next() - 0.5) * 1024.0,
                    (next() - 0.5) * 256.0,
                    1.0 / (0.25 + 100.0 * next()),
                    1.0 / (0.25 + 100.0 * next()),
                ],
                other: [i, 0xffff_ffff, 0x8000_0000, 0x7f80_0001],
            })
            .collect()
    }

    fn scalar(vertices: &mut [Vertex], c: Coefficients) {
        for v in vertices {
            project_x87(v, &c);
        }
    }

    #[test]
    fn extreme_coefficients_keep_the_whole_original_loop() {
        let mut c = Coefficients {
            scale: [1.0; 3],
            center: [0.0; 3],
            depth_bias: 0.0,
        };
        assert!(can_project(c, Precision::Single));
        c.scale[1] = -f32::MIN_POSITIVE;
        assert!(!can_project(c, Precision::Single));
        assert!(can_project(c, Precision::Double));
        c.scale[1] = f32::NAN;
        assert!(!can_project(c, Precision::Double));
    }

    #[test]
    fn only_a_bounded_native_scratch_frame_is_eligible() {
        let mut frame = [0u32; 40];
        let at = |offset: isize| (20 + offset / 4) as usize;
        let owner = 0x12000;
        frame[at(0x08)] = owner as u32 + 0x434;
        frame[at(0x14)] = 252;
        frame[at(0x18)] = 0x148;
        frame[at(-0x34)] = 1280.0f32.to_bits();
        frame[at(-0x44)] = 1279.5f32.to_bits();
        let decode =
            |row: &[u32; 40], owner| unsafe { staging(row.as_ptr().add(20).cast(), owner) };
        let (base, count, c) = decode(&frame, owner).unwrap();
        assert_eq!(
            (base, count, c.scale[0], c.center[0]),
            (owner + 0x434, 252, 1280.0, 1279.5)
        );
        assert!(decode(&frame, owner - 4).is_none());
        for n in [0, 2, 253, 2019, u32::MAX] {
            let mut foreign = frame;
            foreign[at(0x14)] = n;
            assert!(decode(&foreign, owner).is_none());
        }
        frame[at(0x18)] = 0x348;
        assert!(decode(&frame, owner).is_none());
    }

    #[test]
    fn depth_offset_is_scaled_by_reciprocal_w_before_bias() {
        let c = Coefficients {
            scale: [1.0, 1.0, 1.0],
            center: [0.0, 0.0, -1.0],
            depth_bias: 0.125,
        };
        // At eye z=4, with reciprocal w=1/4: (4-1)/4+1/8.
        // The rejected order instead returned 1/8.
        let v = Vertex {
            screen: [0., 0., 4., 0.25],
            other: [0; 4],
        };
        for mode in [Precision::Single, Precision::Double] {
            let mut rows = [v];
            unsafe { project(&mut rows, c, mode) };
            assert_eq!(rows[0].screen[2], 0.875);
        }
    }

    /// The installed stock routine is an independent oracle. The verified
    /// extract has no absolute relocations or external calls: only reads
    /// from a provided frame, writes to scratch and local branches.
    #[test]
    #[ignore = "requires the known local Porsche.exe fixture"]
    fn matches_original_binary_screen_loop() {
        use core::{arch::asm, ffi::c_void};
        unsafe extern "system" {
            fn VirtualAlloc(
                address: *mut c_void,
                size: usize,
                alloc: u32,
                protect: u32,
            ) -> *mut c_void;
            fn VirtualProtect(
                address: *mut c_void,
                size: usize,
                protect: u32,
                old: *mut u32,
            ) -> i32;
            fn VirtualFree(address: *mut c_void, size: usize, free: u32) -> i32;
            fn GetCurrentProcess() -> *mut c_void;
            fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize)
            -> i32;
        }

        #[unsafe(naked)]
        unsafe extern "C" fn invoke(_body: *const c_void, _frame: *const u32) {
            core::arch::naked_asm!(
                "push ebp",
                "push esi",
                "push edi",
                "mov ebp, [esp+20]",
                "call dword ptr [esp+16]",
                "pop edi",
                "pop esi",
                "pop ebp",
                "ret",
            );
        }
        let path = std::env::var_os("NFS5_REFERENCE_EXE").expect("checked reference Porsche.exe");
        let binary = std::fs::read(path).unwrap();
        let body = &binary[0x144575..0x1445f8];
        let hash = body.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
        assert_eq!(hash, 0xad0c_4380_7535_3c38);
        // Execute only the verified original block in a test-private page.
        // Its exit falls through to the appended RET instead of touching
        // engine state. No fixture executable is changed.
        let page = unsafe { VirtualAlloc(core::ptr::null_mut(), body.len() + 1, 0x3000, 4) };
        assert!(!page.is_null());
        struct Page(*mut c_void);
        impl Drop for Page {
            fn drop(&mut self) {
                unsafe {
                    VirtualFree(self.0, 0, 0x8000);
                }
            }
        }
        let _owned = Page(page);
        unsafe {
            core::ptr::copy_nonoverlapping(body.as_ptr(), page.cast::<u8>(), body.len());
            *page.cast::<u8>().add(body.len()) = 0xc3;
            let mut old = 0;
            assert_ne!(VirtualProtect(page, body.len() + 1, 0x20, &mut old), 0);
            assert_ne!(
                FlushInstructionCache(GetCurrentProcess(), page, body.len() + 1),
                0
            );
        }
        let mut original_cw = 0u16;
        unsafe {
            asm!("fnstcw word ptr [{}]", in(reg)&mut original_cw, options(nostack, preserves_flags));
        }
        struct ControlWord(u16);
        impl Drop for ControlWord {
            fn drop(&mut self) {
                unsafe {
                    asm!("fldcw word ptr [{}]", in(reg)&self.0, options(nostack, preserves_flags));
                }
            }
        }
        let _restore_cw = ControlWord(original_cw);
        for (mode, word) in [
            (Precision::Single, 0x007fu16),
            (Precision::Double, 0x027fu16),
        ] {
            unsafe {
                asm!("fldcw word ptr [{}]", in(reg)&word, options(nostack, preserves_flags));
            }
            for mirror in [false, true] {
                let c = Coefficients {
                    scale: [if mirror { -360.14 } else { 1280.01 }, 720.0, 1.0000154],
                    center: [1278.5095, 720.01, -1.0000154],
                    depth_bias: 0.000137,
                };
                let base = vertices();
                let mut expected = base[..252].to_vec();
                for v in &mut expected {
                    // Simulate the prior engine stage: z is eye depth.
                    v.screen[2] = 1.0 / v.screen[3];
                }
                let base = expected.clone();
                let mut actual = base.clone();
                let mut frame = [0u32; 80];
                let at = |offset: isize| (40 + offset / 4) as usize;
                frame[at(0x08)] = expected.as_mut_ptr() as u32;
                frame[at(0x14)] = expected.len() as u32;
                frame[at(-0x28)] = c.depth_bias.to_bits();
                for k in 0..3 {
                    frame[at(-0x34 + 4 * k as isize)] = c.scale[k].to_bits();
                    frame[at(-0x44 + 4 * k as isize)] = c.center[k].to_bits();
                }
                let top = unsafe { frame.as_ptr().add(40) };
                unsafe {
                    invoke(page, top);
                    project(&mut actual, c, mode);
                }
                for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
                    assert_eq!(
                        a.screen.map(f32::to_bits),
                        e.screen.map(f32::to_bits),
                        "stock binary: precision={word:x}, mirror={mirror}, vertex={i}"
                    );
                    assert_eq!(a.other, e.other);
                }
                if std::env::var_os("NFS5_BENCH_PROJECTION").is_some() {
                    let measure = |fast| {
                        let t = Instant::now();
                        for _ in 0..5000 {
                            expected.copy_from_slice(black_box(&base));
                            if fast {
                                unsafe { project(black_box(&mut expected), c, mode) };
                            } else {
                                unsafe { invoke(page, top) };
                            }
                        }
                        t.elapsed()
                    };
                    let mut measure = measure;
                    eprintln!(
                        "native binary: precision={word:x} mirror={mirror}: original={:?}, SIMD={:?}",
                        measure(false),
                        measure(true)
                    );
                }
            }
        }
    }

    #[test]
    fn original_precision_and_rounding_must_be_supported() {
        assert!(matches!(
            Precision::verified(0x007f, 0x1f80),
            Some(Precision::Single)
        ));
        assert!(matches!(
            Precision::verified(0x027f, 0x1f80),
            Some(Precision::Double)
        ));
        assert!(Precision::verified(0x037f, 0x1f80).is_none());
        assert!(Precision::verified(0x087f, 0x1f80).is_none());
        assert!(Precision::verified(0x027f, 0x9f80).is_none());
        assert!(Precision::verified(0x027f, 0x1fc0).is_none());
        assert!(Precision::verified(0x027e, 0x1f80).is_none());
    }

    #[test]
    fn matches_x87_for_both_precisions_and_views() {
        use core::arch::asm;
        struct ControlWord(u16);
        impl Drop for ControlWord {
            fn drop(&mut self) {
                unsafe {
                    asm!("fldcw word ptr [{}]", in(reg)&self.0, options(nostack, preserves_flags));
                }
            }
        }
        let mut original = ControlWord(0);
        unsafe {
            asm!("fnstcw word ptr [{}]", in(reg)&mut original.0, options(nostack, preserves_flags));
        }
        for (mode, word) in [
            (Precision::Single, 0x007fu16),
            (Precision::Double, 0x027fu16),
        ] {
            unsafe {
                asm!("fldcw word ptr [{}]", in(reg)&word, options(nostack, preserves_flags));
            }
            for mirror in [false, true] {
                let c = Coefficients {
                    scale: [if mirror { -360.14 } else { 1280.01 }, 720.0, -1.0000154],
                    center: [1278.5095, 720.01, 1.0000154],
                    depth_bias: 0.000137,
                };
                assert!(c.valid());
                let mut src = vertices();
                src[2].screen[1] = -f32::MIN_POSITIVE;
                src[8].screen[0] = -0.0;
                src[22].screen[0] = f32::INFINITY;
                let mut expected = src.clone();
                let mut actual = src.clone();
                scalar(&mut expected, c);
                assert!(can_project(c, mode));
                unsafe { project(&mut actual, c, mode) };
                for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
                    assert_eq!(
                        a.screen.map(f32::to_bits),
                        e.screen.map(f32::to_bits),
                        "vertex {i}, precision {word:x}, mirror {mirror}"
                    );
                    assert_eq!(a.other, e.other);
                }
                if std::env::var_os("NFS5_BENCH_PROJECTION").is_some() {
                    let measure = |fast| {
                        let src = &src[..252];
                        let mut v = src.to_vec();
                        let start = Instant::now();
                        for _ in 0..1600 {
                            v.copy_from_slice(black_box(src));
                            if fast {
                                if can_project(black_box(c), mode) {
                                    unsafe { project(black_box(&mut v), c, mode) };
                                } else {
                                    scalar(black_box(&mut v), c);
                                }
                            } else {
                                scalar(black_box(&mut v), c);
                            }
                        }
                        start.elapsed()
                    };
                    eprintln!(
                        "403200 vertices in 252-vertex groups precision={word:x} mirror={mirror}: x87={:?} SSE2={:?}",
                        measure(false),
                        measure(true)
                    );
                }
            }
        }
    }
}
