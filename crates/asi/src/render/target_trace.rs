//! Observe target bindings from actual DX11 calls. It does not retain or use
//! any COM interface outside the original setter's live call.

use core::ffi::c_void;
use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{arm, d3d11, pass_trace, slots};
use crate::{iat, log, patch};

const INIT_SITE: usize = 0x0057_58C3;
const OM_SET_RENDER_TARGETS: usize = 33;
// The reference DX11 driver's five direct OMSetRenderTargets call sites.
const SITES: [(usize, u8); 5] = [
    (0x4026, 0x91),
    (0x43cd, 0x91),
    (0x4873, 0x91),
    (0x5a98, 0x90),
    (0x96d7, 0x90),
];
const DRAW_INDEXED_SITE: usize = 0x6ed2;
const DRAW_BUDGET: usize = 12;
const DRAW_RECTS: usize = 6;
static GPU_SEQUENCE: AtomicU32 = AtomicU32::new(0);
static GPU_COUNT: AtomicUsize = AtomicUsize::new(0);
static GPU_TRACE: Mutex<DrawTrace> = Mutex::new(DrawTrace {
    quota: Vec::new(),
    pending: Vec::new(),
});

#[derive(Clone, Copy, Debug)]
pub(super) struct QueueCursor {
    vb: usize,
    ve: usize,
    ib: usize,
    ie: usize,
    epoch: u32,
}
struct QueueMarker {
    clip: u32,
    material: u32,
    first: usize,
    count: usize,
    vb: usize,
    ib: usize,
    first_position: [u8; 16],
    preview: Option<super::stock_preview::Candidate>,
    target: Option<TargetBinding>,
}
impl QueueMarker {
    fn present(&self, q: QueueCursor, gpu_count: usize) -> bool {
        q.vb == self.vb
            && q.ib == self.ib
            && self
                .first
                .checked_add(self.count)
                .is_some_and(|end| end <= gpu_count)
            && q.ve
                .checked_sub(q.vb)
                .is_some_and(|len| self.first < len / 40)
            && self
                .first
                .checked_mul(40)
                .and_then(|off| q.vb.checked_add(off))
                .is_some_and(|address| {
                    let mut data = [0; 16];
                    patch::read_bytes(address, &mut data) && data == self.first_position
                })
    }
    fn entire_queue_matches(&self, q: QueueCursor, gpu_count: usize) -> bool {
        let Some(preview) = &self.preview else {
            return false;
        };
        if self.first != 0
            || self.count != gpu_count
            || preview.staging.len() != gpu_count
            || q.ve.checked_sub(q.vb) != gpu_count.checked_mul(40)
            || q.ie.checked_sub(q.ib) != gpu_count.checked_mul(2)
            || !self.present(q, gpu_count)
        {
            return false;
        }
        let mut v = vec![0; gpu_count * 40];
        let mut i = vec![0; gpu_count * 2];
        if !patch::read_bytes(q.vb, &mut v) || !patch::read_bytes(q.ib, &mut i) {
            return false;
        }
        preview
            .staging
            .iter()
            .zip(v.as_chunks::<40>().0)
            .zip(i.as_chunks::<2>().0)
            .enumerate()
            .all(|(at, ((row, bytes), index))| {
                *index == (at as u16).to_le_bytes()
                    && bytes[..32]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(row)
                        .all(|(word, &want)| *word == want.to_le_bytes())
                    && bytes[32..] == [0; 8]
            })
    }
}
thread_local! {
    static FLUSH_EPOCH: Cell<u32> = const { Cell::new(0) };
    static MARKERS: std::cell::RefCell<Vec<QueueMarker>> = const { std::cell::RefCell::new(Vec::new()) };
}
pub(super) fn queue_cursor(context: usize) -> Option<QueueCursor> {
    let object = driver_object(context)?;
    Some(QueueCursor {
        vb: word_at(object.checked_add(0x180)?)?,
        ve: word_at(object.checked_add(0x184)?)?,
        ib: word_at(object.checked_add(0x18c)?)?,
        ie: word_at(object.checked_add(0x190)?)?,
        epoch: FLUSH_EPOCH.get(),
    })
}
impl QueueCursor {
    fn empty(self) -> bool {
        self.vb >= 0x10000 && self.ib >= 0x10000 && self.vb == self.ve && self.ib == self.ie
    }
    fn same_empty(self, other: Self) -> bool {
        self.empty()
            && other.empty()
            && self.vb == other.vb
            && self.ib == other.ib
            && self.epoch == other.epoch
    }
}

/// The game has already prepared the vertices and selected its material.
/// Only skip native append with an empty queue, after asking the stock
/// driver to establish the exact material it would use during a flush.
pub(super) unsafe fn try_before_append(
    entry: usize,
    before: QueueCursor,
    target: TargetBinding,
    clip: u32,
    preview: &super::stock_preview::Candidate,
) -> bool {
    if !super::stock_preview::before_append()
        || !before.empty()
        || target.count != 1
        || current() != Some(target)
        || pass_trace::SEQUENCE.load(Ordering::Relaxed) != clip
        || pass_trace::lookup(clip) != Some(preview.rect)
        || !super::stock_preview::wanted(preview.rect)
    {
        return false;
    }
    let base = MATERIAL_DRIVER.load(Ordering::Acquire);
    if base == 0 || base.checked_add(0xcd81) != Some(entry) {
        return false;
    }
    let Some(object) = driver_object(target.context) else {
        return false;
    };
    let Some(bind_at) = base.checked_add(0x3788) else {
        return false;
    };
    let mut code = [0; 12];
    if !patch::read_bytes(bind_at, &mut code)
        || code[..9] != [0x55, 0x8b, 0xec, 0x81, 0xec, 0x44, 0x02, 0, 0]
        || object.checked_add(0x28).and_then(word_at).unwrap_or(0) == 0
        || object.checked_add(0xe0).and_then(word_at).unwrap_or(0) == 0
        || object.checked_add(0xe4).and_then(word_at).unwrap_or(0) == 0
    {
        return false;
    }
    let Some(mutability) = vertex_material(entry, target) else {
        return false;
    };
    if mutability.pending_state
        || mutability.fog
        || mutability.dual_uv
        || mutability.force_white
        || mutability.depth_bias != 0.0
    {
        return false;
    }

    let native_bind: unsafe extern "thiscall" fn(*mut c_void) =
        unsafe { core::mem::transmute(bind_at) };
    unsafe { native_bind(object as *mut c_void) };
    if current() != Some(target)
        || pass_trace::SEQUENCE.load(Ordering::Relaxed) != clip
        || !queue_cursor(target.context).is_some_and(|after| before.same_empty(after))
    {
        return false;
    }
    let result = unsafe {
        super::stock_preview::submit(
            d3d11::Com(target.context as *mut c_void),
            preview,
            [target.color, target.depth],
        )
    };
    if result.is_none() {
        return false;
    }
    log::info(format!(
        "stock vertex preview: skipped native append and upload clip={clip} rect={:?} indices={} payload_bytes={}",
        preview.rect,
        preview.staging.len(),
        preview.staging.len() * 42
    ));
    true
}

pub(super) fn mark_submission(
    before: QueueCursor,
    target: TargetBinding,
    (clip, material): (u32, u32),
    count: usize,
    first_position: [u8; 16],
    preview: Option<super::stock_preview::Candidate>,
) {
    let Some(after) = queue_cursor(target.context) else {
        return;
    };
    let Some(vertices) = count.checked_mul(40) else {
        return;
    };
    let Some(indices) = count.checked_mul(2) else {
        return;
    };
    let (Some(v), Some(i)) = (
        before.ve.checked_sub(before.vb),
        before.ie.checked_sub(before.ib),
    ) else {
        return;
    };
    if count == 0
        || before.vb < 0x10000
        || before.ib < 0x10000
        || before.epoch != after.epoch
        || before.vb != after.vb
        || before.ib != after.ib
        || !v.is_multiple_of(40)
        || !i.is_multiple_of(2)
        || v / 40 != i / 2
        || after.ve.checked_sub(before.ve) != Some(vertices)
        || after.ie.checked_sub(before.ie) != Some(indices)
    {
        return;
    }
    MARKERS.with_borrow_mut(|markers| {
        if markers.len() < 12 {
            markers.push(QueueMarker {
                clip,
                material,
                first: i / 2,
                count,
                vb: before.vb,
                ib: before.ib,
                first_position,
                preview,
                target: Some(target),
            });
        }
    });
}

#[derive(Debug)]
struct BoundDraw {
    rect: [i32; 4],
    clip: u32,
    arguments: (u32, u32, i32),
    targets: [usize; 2],
    resources: [usize; 7],
    viewport: (u32, [d3d11::Viewport; 1]),
    blend: ([f32; 4], u32),
    stencil: u32,
    matched: Vec<(u32, u32, usize, usize)>,
}
struct DrawTrace {
    quota: Vec<([i32; 4], bool, usize)>,
    pending: Vec<BoundDraw>,
}
impl DrawTrace {
    fn spend(&mut self, rect: [i32; 4], linked: bool) -> bool {
        if let Some((_, _, count)) = self
            .quota
            .iter_mut()
            .find(|(r, tagged, _)| *r == rect && *tagged == linked)
        {
            if *count >= DRAW_BUDGET {
                return false;
            }
            *count += 1;
            return true;
        }
        if self
            .quota
            .iter()
            .filter(|(_, tagged, _)| *tagged == linked)
            .count()
            >= DRAW_RECTS
        {
            return false;
        }
        self.quota.push((rect, linked, 1));
        true
    }
}
unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
}

pub(super) unsafe extern "system" fn draw_indexed(
    context: *mut c_void,
    count: u32,
    start: u32,
    base: i32,
) {
    // All COM calls happen while the original method's context is live.
    // The reporter sees only values; queried interfaces are released here.
    let ctx = d3d11::Com(context);
    let error = unsafe { GetLastError() };
    let markers = MARKERS.with_borrow_mut(core::mem::take);
    FLUSH_EPOCH.set(FLUSH_EPOCH.get().wrapping_add(1));
    let cursor = (!markers.is_empty())
        .then(|| queue_cursor(context as usize))
        .flatten();
    let clip = pass_trace::SEQUENCE.load(Ordering::Relaxed);
    let mut replaced = false;
    if !super::stock_preview::before_append()
        && let Some(q) = cursor
        && markers.len() == 1
        && let Some(marker) = markers.first()
        && marker.clip == clip
        && let Some(target) = marker.target
        && current() == Some(target)
        && let Some(preview) = &marker.preview
        && super::pre_gather::package_sampling()
        && pass_trace::lookup(clip) == Some(preview.rect)
        && super::stock_preview::wanted(preview.rect)
        && marker.entire_queue_matches(q, count as usize)
        && unsafe { super::stock_preview::submit(ctx, preview, [target.color, target.depth]) }
            .is_some()
    {
        log::info(format!(
            "stock vertex preview: replaced complete native draw clip={clip} rect={:?} indices={count}",
            preview.rect
        ));
        replaced = true;
    }
    let matched = cursor
        .map(|q| {
            markers
                .iter()
                .filter(|m| m.present(q, count as usize))
                .map(|m| (m.clip, m.material, m.first, m.count))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if MATERIAL_DRIVER.load(Ordering::Acquire) != 0
        && GPU_COUNT.load(Ordering::Relaxed) < 2 * DRAW_RECTS * DRAW_BUDGET
        && super::pre_gather::package_sampling()
        && (!matched.is_empty() || GPU_SEQUENCE.fetch_add(1, Ordering::Relaxed) & 127 == 0)
        && current().is_some_and(|t| t.context == context as usize)
    {
        let clip = pass_trace::SEQUENCE.load(Ordering::Relaxed);
        if let Some(rect) = pass_trace::lookup(clip)
            && let Ok(mut trace) = GPU_TRACE.try_lock()
            && trace.spend(rect, !matched.is_empty())
        {
            let (rt, depth) = unsafe { ctx.om_get_render_targets() };
            let (blend, factor, mask) = unsafe { ctx.om_get_blend_state() };
            let (depth_mode, stencil) = unsafe { ctx.om_get_depth_stencil_state() };
            let objects = unsafe {
                [
                    ctx.ps_get_shader(),
                    ctx.ps_get_constant_buffer(),
                    ctx.ps_get_shader_resource(),
                    ctx.ps_get_sampler(),
                    ctx.rs_get_state(),
                    blend,
                    depth_mode,
                ]
            };
            let viewport = unsafe { ctx.rs_get_viewports() };
            trace.pending.push(BoundDraw {
                rect,
                clip,
                arguments: (count, start, base),
                targets: [rt.0 as usize, depth.0 as usize],
                resources: objects.map(|c| c.0 as usize),
                viewport,
                blend: (factor, mask),
                stencil,
                matched,
            });
            for obj in objects.into_iter().chain([rt, depth]) {
                unsafe { obj.release() };
            }
            GPU_COUNT.fetch_add(1, Ordering::Relaxed);
        }
    }
    unsafe {
        SetLastError(error);
        if !replaced {
            ctx.draw_indexed(count, start, base)
        }
    };
}

pub(super) fn report_draws() {
    let Ok(mut trace) = GPU_TRACE.try_lock() else {
        return;
    };
    let rows = core::mem::take(&mut trace.pending);
    drop(trace);
    for r in rows {
        log::info(format!(
            "native GPU draw state: clip={} rect={:?} args={:?} targets={:x?} ps_cb_texture_sampler_raster_blend_depth={:x?} viewport={:?} blend={:?} stencil={} track_queue_matches={:?}",
            r.clip,
            r.rect,
            r.arguments,
            r.targets,
            r.resources,
            r.viewport,
            r.blend,
            r.stencil,
            r.matched
        ));
    }
}

static MATERIAL_DRIVER: AtomicUsize = AtomicUsize::new(0);
static DRIVER: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct TargetBinding {
    pub context: usize,
    pub color: usize,
    pub depth: usize,
    pub count: u32,
}
thread_local! {
    static BINDING: Cell<Option<TargetBinding>> = const { Cell::new(None) };
}

type SetTargets = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void, *mut c_void);
type Init = unsafe extern "system" fn() -> u32;

pub(super) fn current() -> Option<TargetBinding> {
    (DRIVER.load(Ordering::Acquire) != 0)
        .then(|| BINDING.get())
        .flatten()
}

/// Pending driver-side vertex state, not the bound D3D pipeline. The
/// descriptor in the engine draw record alone cannot prove these values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct VertexMaterial {
    pub depth_bias: f32,
    pub force_white: bool,
    pub dual_uv: bool,
    pub fog: bool,
    pub pending_state: bool,
}

impl VertexMaterial {
    fn decode(bytes: [u8; 7], dirty: u8) -> Option<Self> {
        let depth_bias = f32::from_le_bytes(bytes[..4].try_into().ok()?);
        if !depth_bias.is_finite() || !(0..=1).contains(&dirty) || bytes[4..].iter().any(|&v| v > 1)
        {
            return None;
        }
        Some(Self {
            depth_bias,
            force_white: bytes[4] != 0,
            dual_uv: bytes[5] != 0,
            fog: bytes[6] != 0,
            pending_state: dirty != 0,
        })
    }
}

fn word_at(addr: usize) -> Option<usize> {
    let mut bytes = [0; 4];
    patch::read_bytes(addr, &mut bytes).then(|| u32::from_le_bytes(bytes) as usize)
}

fn driver_object(context: usize) -> Option<usize> {
    let base = MATERIAL_DRIVER.load(Ordering::Acquire);
    if base == 0 || context == 0 {
        return None;
    }
    let object = word_at(base.checked_add(0x34a38)?)?;
    (object >= 0x10000 && word_at(object.checked_add(0x10)?)? == context).then_some(object)
}

/// Sample only from the verified driver's own render thread/context.
pub(super) fn viewport_extent() -> Option<[u32; 2]> {
    let target = current()?;
    driver_object(target.context)?;
    let (n, [v]) = unsafe { d3d11::Com(target.context as *mut c_void).rs_get_viewports() };
    (n == 1
        && v.top_left_x == 0.0
        && v.top_left_y == 0.0
        && v.min_depth == 0.0
        && v.max_depth == 1.0
        && (1.0..=16384.0).contains(&v.width)
        && (1.0..=16384.0).contains(&v.height)
        && v.width.fract() == 0.0
        && v.height.fract() == 0.0)
        .then_some([v.width as u32, v.height as u32])
}

/// Read-only witness, limited to already sampled draws on the bound context.
/// Never follow a foreign draw slot or use the pointer to call driver methods.
pub(super) fn vertex_material(draw: usize, target: TargetBinding) -> Option<VertexMaterial> {
    let base = MATERIAL_DRIVER.load(Ordering::Acquire);
    if base == 0 || base.checked_add(0xcd81)? != draw || target.context == 0 {
        return None;
    }
    // The verified draw export resolves its singleton via the relocated
    // global at RVA 34a38; the object's +10 is its immediate context.
    let object = driver_object(target.context)?;
    let mut flags = [0; 7];
    let mut dirty = [0; 1];
    if !patch::read_bytes(object.checked_add(0x88a0)?, &mut flags)
        || !patch::read_bytes(object.checked_add(0x8a40)?, &mut dirty)
    {
        return None;
    }
    VertexMaterial::decode(flags, dirty[0])
}

pub(crate) unsafe fn install() {
    match unsafe {
        patch::redirect_slot_call(
            INIT_SITE,
            arm::slot_call(slots::INIT),
            init as *const () as usize,
        )
    } {
        Ok(()) => log::info("geometry target trace: renderer init gate armed"),
        Err(error) => log::warn(format!(
            "geometry target trace: init gate not armed: {error}"
        )),
    }
}

unsafe extern "system" fn init() -> u32 {
    let entry = unsafe { patch::read_u32(slots::INIT) } as usize;
    if entry == 0 {
        return 0;
    }
    BINDING.set(None);
    MARKERS.with_borrow_mut(Vec::clear);
    super::stock_preview::reset_gpu();
    unsafe { arm_for_driver(entry) };
    let original: Init = unsafe { core::mem::transmute(entry) };
    unsafe { original() }
}

const fn instruction(modrm: u8) -> [u8; 6] {
    [0xff, modrm, 0x84, 0, 0, 0]
}

unsafe fn arm_for_driver(init_entry: usize) {
    MATERIAL_DRIVER.store(0, Ordering::Release);
    let old_driver = DRIVER.swap(0, Ordering::AcqRel);
    let Some(module) = (unsafe { iat::module_of(init_entry) }) else {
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
        || unsafe { iat::export_address(base, "_THRASH_init@0") } != Some(init_entry as u32)
    {
        log::info("geometry target trace: original DX11 init export was not selected");
        return;
    }
    if SITES.iter().any(|&(rva, modrm)| {
        let mut bytes = [0; 6];
        !patch::read_bytes(base + rva, &mut bytes) || bytes != instruction(modrm)
    }) {
        // This happens on unsupported driver builds or a reinit of the already
        // patched image. Do not treat any previous target as current.
        log::info(format!(
            "geometry target trace: driver site bytes differ (previously armed: {})",
            old_driver == base
        ));
        return;
    }
    let mut count = 0;
    for (rva, modrm) in SITES {
        match unsafe {
            patch::redirect_slot_call(
                base + rva,
                instruction(modrm),
                set_targets as *const () as usize,
            )
        } {
            Ok(()) => count += 1,
            Err(error) => log::warn(format!(
                "geometry target trace skipped driver RVA {rva:#x}: {error}"
            )),
        }
    }
    if count == SITES.len() {
        DRIVER.store(base, Ordering::Release);
        // Bind private offsets only for the already validated stock binary.
        if super::append_shadow::reference_file(&path)
            && unsafe { iat::export_address(base, "_THRASH_drawtrimesh@12") }
                == Some((base + 0xcd81) as u32)
        {
            MATERIAL_DRIVER.store(base, Ordering::Release);
            match unsafe {
                patch::redirect_draw_indexed(
                    base + DRAW_INDEXED_SITE,
                    draw_indexed as *const () as usize,
                )
            } {
                Ok(()) => log::info("geometry target trace: native DrawIndexed observation armed"),
                Err(error) => log::info(format!(
                    "geometry target trace: DrawIndexed left untouched: {error}"
                )),
            }
        }
    }
    log::info(format!(
        "geometry target trace armed: {count}/{} driver sites",
        SITES.len()
    ));
}

unsafe fn call_observed(
    native: SetTargets,
    context: *mut c_void,
    count: u32,
    color: *const *mut c_void,
    depth: *mut c_void,
    enabled: bool,
) {
    let sample = if enabled && count <= 8 && (count == 0 || !color.is_null()) {
        // Even a zero-target depth-only binding is distinct from an unknown one.
        let first = if count == 0 {
            0
        } else {
            (unsafe { *color }) as usize
        };
        Some(TargetBinding {
            context: context as usize,
            color: first,
            depth: depth as usize,
            count,
        })
    } else {
        None
    };
    unsafe { native(context, count, color, depth) };
    if enabled {
        BINDING.set(sample);
    }
}

unsafe extern "system" fn set_targets(
    context: *mut c_void,
    count: u32,
    color: *const *mut c_void,
    depth: *mut c_void,
) {
    // Identical COM method lookup to the verified original driver instruction.
    let vtable = unsafe { *context.cast::<*const usize>() };
    let address = unsafe { *vtable.add(OM_SET_RENDER_TARGETS) };
    let native: SetTargets = unsafe { core::mem::transmute(address) };
    let enabled = DRIVER.load(Ordering::Acquire) != 0 && super::pre_gather::sampling();
    unsafe { call_observed(native, context, count, color, depth, enabled) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    static SEEN: AtomicU32 = AtomicU32::new(0);
    unsafe extern "system" fn original(
        context: *mut c_void,
        count: u32,
        color: *const *mut c_void,
        depth: *mut c_void,
    ) {
        let first = if count == 0 {
            0
        } else {
            (unsafe { *color }) as usize
        };
        SEEN.store(
            (context as usize + count as usize + first + depth as usize) as u32,
            Ordering::Relaxed,
        );
    }

    #[test]
    fn setter_observes_and_forwards_without_retaining_interfaces() {
        let context = 20usize as *mut c_void;
        let color = 50usize as *mut c_void;
        let depth = 60usize as *mut c_void;
        unsafe { call_observed(original, context, 1, &color, depth, true) };
        assert_eq!(SEEN.load(Ordering::Relaxed), 131);
        assert_eq!(
            BINDING.get(),
            Some(TargetBinding {
                context: 20,
                color: 50,
                depth: 60,
                count: 1
            })
        );
        unsafe { call_observed(original, context, 0, core::ptr::null(), depth, true) };
        assert_eq!(SEEN.load(Ordering::Relaxed), 80);
        assert_eq!(BINDING.get().unwrap().color, 0);
        BINDING.set(None);
    }

    #[test]
    fn vertex_material_keeps_pending_state_separate_and_rejects_unknown_flags() {
        let mut bytes = [0; 7];
        bytes[..4].copy_from_slice(&0.125_f32.to_le_bytes());
        bytes[6] = 1;
        let clean = VertexMaterial::decode(bytes, 0).unwrap();
        assert_eq!(clean.depth_bias, 0.125);
        assert!(clean.fog);
        assert!(!clean.force_white && !clean.dual_uv && !clean.pending_state);
        assert!(VertexMaterial::decode(bytes, 1).unwrap().pending_state);
        assert!(VertexMaterial::decode(bytes, 2).is_none());
        bytes[5] = 2;
        assert!(VertexMaterial::decode(bytes, 0).is_none());
        bytes[5] = 0;
        bytes[..4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(VertexMaterial::decode(bytes, 0).is_none());
    }

    #[test]
    fn queue_evidence_rejects_replaced_bytes_and_outside_gpu_range() {
        let bytes = [0x55u8; 80];
        let vb = bytes.as_ptr() as usize;
        let q = QueueCursor {
            vb,
            ve: vb + 80,
            ib: 0x30000,
            ie: 0x30004,
            epoch: 0,
        };
        let row = QueueMarker {
            clip: 10,
            material: 11,
            first: 1,
            count: 1,
            vb,
            ib: q.ib,
            first_position: [0x55; 16],
            preview: None,
            target: None,
        };
        assert!(row.present(q, 2));
        assert!(!row.present(q, 1));
        assert!(!row.present(QueueCursor { ib: 0x40000, ..q }, 2));
        assert!(
            !QueueMarker {
                first_position: [0; 16],
                ..row
            }
            .present(q, 2)
        );
    }

    #[test]
    fn early_path_requires_two_identical_empty_queue_boundaries() {
        let q = QueueCursor {
            vb: 0x30000,
            ve: 0x30000,
            ib: 0x40000,
            ie: 0x40000,
            epoch: 5,
        };
        assert!(q.same_empty(q));
        assert!(!q.same_empty(QueueCursor { epoch: 6, ..q }));
        assert!(!q.same_empty(QueueCursor { ve: q.ve + 40, ..q }));
        assert!(!q.same_empty(QueueCursor { ie: q.ie + 2, ..q }));
        assert!(!q.same_empty(QueueCursor {
            vb: 0x50000,
            ve: 0x50000,
            ..q
        }));
    }

    #[test]
    fn stock_preview_requires_the_complete_unmodified_queue() {
        use nfs5_custom_tracks_core::static_projection::StaticProjection;
        let mut bytes = vec![0u8; 3 * 40];
        let index = [0u8, 0, 1, 0, 2, 0];
        let projection = StaticProjection::new(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            [16.0, 16.0, 1.0],
            [16.0, 16.0, -0.1],
            0.0,
        )
        .unwrap();
        let mut preview =
            super::super::stock_preview::fixture_candidate(projection, Vec::new(), Vec::new());
        preview.staging = vec![[0; 8]; 3];
        let vb = bytes.as_ptr() as usize;
        let ib = index.as_ptr() as usize;
        let q = QueueCursor {
            vb,
            ve: vb + bytes.len(),
            ib,
            ie: ib + index.len(),
            epoch: 0,
        };
        let row = QueueMarker {
            clip: 10,
            material: 11,
            first: 0,
            count: 3,
            vb,
            ib,
            first_position: [0; 16],
            preview: Some(preview),
            target: None,
        };
        assert!(row.entire_queue_matches(q, 3));
        assert!(!row.entire_queue_matches(q, 6));
        bytes[43] = 1;
        std::hint::black_box(&bytes);
        assert!(!row.entire_queue_matches(q, 3));
    }

    #[test]
    fn generic_samples_do_not_consume_tagged_queue_budget() {
        let mut trace = DrawTrace {
            quota: Vec::new(),
            pending: Vec::new(),
        };
        let rect = [918, 0, 1638, 252];
        for _ in 0..DRAW_BUDGET {
            assert!(trace.spend(rect, false));
        }
        assert!(!trace.spend(rect, false));
        assert!(trace.spend(rect, true));
    }

    #[test]
    fn expected_driver_calls_are_com_slot_33() {
        assert_eq!(OM_SET_RENDER_TARGETS * 4, 0x84);
        assert_eq!(instruction(0x91), [0xff, 0x91, 0x84, 0, 0, 0]);
        assert_eq!(instruction(0x90), [0xff, 0x90, 0x84, 0, 0, 0]);
    }
}
