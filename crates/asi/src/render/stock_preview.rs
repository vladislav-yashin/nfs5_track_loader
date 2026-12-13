//! Opt-in visual preview only: swap a complete, verified native queue
//! at the actual DrawIndexed boundary. Native gather/upload is still paid.

use super::{
    d3d11::{self, Com},
    mapped_track, shader,
};
use nfs5_custom_tracks_core::{
    static_projection::StaticProjection,
    static_world::{GroupVisibility, StaticVertex, StaticWorld},
};
use std::{
    cell::RefCell,
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

static ENABLED: AtomicBool = AtomicBool::new(false);
static BEFORE_APPEND: AtomicBool = AtomicBool::new(false);
type WorldCache = (u64, Option<(StaticWorld, Option<Arc<UploadImage>>)>);
static WORLD: Mutex<Option<WorldCache>> = Mutex::new(None);
const EARLY_DRAW_LIMIT: u32 = 32;
struct UploadImage {
    vertices: Vec<u8>,
    indices: Vec<u8>,
}
impl UploadImage {
    fn new(vertices: &[StaticVertex], indices: &[u16]) -> Self {
        Self {
            vertices: vertices
                .iter()
                .flat_map(|v| {
                    v.position
                        .into_iter()
                        .chain(v.uv)
                        .chain([v.diffuse])
                        .flat_map(u32::to_le_bytes)
                })
                .collect(),
            indices: indices.iter().copied().flat_map(u16::to_le_bytes).collect(),
        }
    }
}

thread_local! {
    static DONE: RefCell<Vec<([i32; 4], u32)>> = const { RefCell::new(Vec::new()) };
    static GPU: RefCell<Option<GpuWorld>> = const { RefCell::new(None) };
}

pub(crate) fn configure(on: bool, before_append: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    BEFORE_APPEND.store(on && before_append, Ordering::Relaxed);
}

pub(super) fn before_append() -> bool {
    BEFORE_APPEND.load(Ordering::Relaxed)
}

pub(super) fn wanted(rect: [i32; 4]) -> bool {
    ENABLED.load(Ordering::Relaxed)
        && DONE.with_borrow(|done| {
            let limit = if before_append() { EARLY_DRAW_LIMIT } else { 1 };
            done.iter()
                .find(|(r, _)| *r == rect)
                .map_or_else(|| done.len() < 4, |(_, n)| *n < limit)
        })
}

#[cfg(test)]
pub(super) fn cached_resources() -> Option<[usize; 3]> {
    GPU.with_borrow(|slot| {
        slot.as_ref().map(|world| {
            [
                world.vb.0.0 as usize,
                world.ib.0.0 as usize,
                world.vs.0.0 as usize,
            ]
        })
    })
}

pub(super) fn reset_gpu() {
    GPU.with_borrow_mut(|slot| *slot = None);
    DONE.with_borrow_mut(Vec::clear);
}

/// Only on the detached reporter. No native pointers are stored.
pub(super) fn prepare(view: u64, image: &[u8]) {
    // The reporter is the sole writer. Do not hold its mutex throughout
    // package decoding, and don't build upload bytes for observation only.
    if WORLD.lock().map_or(true, |cache| {
        cache.as_ref().is_some_and(|(v, _)| *v == view)
    }) {
        return;
    }
    let world = StaticWorld::prepare(view, image);
    if let Some(world) = &world {
        crate::log::info(format!(
            "static world: prepared {} groups for view {view}",
            world.len()
        ));
    }
    let ready = world.map(|world| {
        let image = ENABLED
            .load(Ordering::Relaxed)
            .then(|| Arc::new(UploadImage::new(world.vertices(), world.indices())));
        (world, image)
    });
    if let Ok(mut cache) = WORLD.lock() {
        *cache = Some((view, ready));
    }
}

/// Shadow forecast made before the native group function. Does not
/// authorize suppression: compare against the real emitted corner count.
pub(super) fn forecast_visibility(
    view: u64,
    offsets: [usize; 2],
    rect: [u32; 4],
    viewport: [u32; 2],
    projection: StaticProjection,
) -> Option<GroupVisibility> {
    let guard = WORLD.try_lock().ok()?;
    let (generation, Some((world, _))) = guard.as_ref()? else {
        return None;
    };
    if *generation != view {
        return None;
    }
    let interior = projection.interior_for_rect(viewport[0], viewport[1], rect)?;
    world.classify(view, offsets[0], offsets[1], &interior)
}

pub(super) struct Candidate {
    view: u64,
    pub rect: [i32; 4],
    pub staging: Vec<[u32; 8]>,
    upload: Arc<UploadImage>,
    vertices: Range<usize>,
    indices: Range<usize>,
    projection: StaticProjection,
}
pub(super) fn candidate(
    view: u64,
    offsets: [usize; 2],
    rect: [i32; 4],
    projection: StaticProjection,
    staging: &[[u32; 8]],
    order: &[i32],
) -> Option<Candidate> {
    if !wanted(rect)
        || staging.is_empty()
        || staging.len() != order.len()
        || !order
            .iter()
            .enumerate()
            .all(|(i, &v)| i32::try_from(i) == Ok(v))
    {
        return None;
    }
    let guard = WORLD.try_lock().ok()?;
    let (generation, Some((world, Some(upload)))) = guard.as_ref()? else {
        return None;
    };
    if *generation != view {
        return None;
    }
    let (vr, ir) = world
        .candidate(view, offsets[0], offsets[1], order.len())?
        .ranges();
    let vertices = world.vertices().get(vr.clone())?;
    let indices = world.indices().get(ir.clone())?;
    for (&i, sample) in indices.iter().zip(staging) {
        let v = vertices.get(usize::from(i))?;
        let calc = projection.staged(v.position.map(f32::from_bits))?;
        let got = sample[..4].iter().map(|&u| f64::from(f32::from_bits(u)));
        if sample[4] != v.diffuse
            || sample[5] != 0
            || sample[6..8] != v.uv
            || !(0.0..=1.0).contains(&calc[2])
            || !got
                .zip(calc)
                .zip([0.005, 0.005, 1e-7, 4e-8])
                .all(|((got, wanted), epsilon)| got.is_finite() && (got - wanted).abs() <= epsilon)
        {
            return None;
        }
    }
    Some(Candidate {
        view,
        rect,
        staging: staging.to_vec(),
        vertices: vr,
        indices: ir,
        upload: Arc::clone(upload),
        projection,
    })
}

#[cfg(test)]
pub(super) fn fixture_candidate(
    projection: StaticProjection,
    vertices: Vec<StaticVertex>,
    indices: Vec<u16>,
) -> Candidate {
    let mut full_vertices = vec![StaticVertex {
        position: [0; 4],
        uv: [0; 2],
        diffuse: 0,
    }];
    full_vertices.extend(vertices.iter().copied());
    let first_end = full_vertices.len();
    full_vertices.extend(vertices.into_iter().map(|mut v| {
        v.diffuse ^= 0x00ff7833;
        v
    }));
    let mut full_indices = vec![0, 0, 0];
    full_indices.extend(indices);
    Candidate {
        view: 0,
        rect: [0; 4],
        staging: Vec::new(),
        projection,
        vertices: 1..first_end,
        indices: 3..full_indices.len(),
        upload: Arc::new(UploadImage::new(&full_vertices, &full_indices)),
    }
}
struct Owned(Com);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { self.0.release() };
    }
}
fn immutable(device: Com, data: &[u8], bind_flags: u32) -> Option<Owned> {
    unsafe {
        device.create_buffer(
            &d3d11::BufferDesc {
                byte_width: data.len().try_into().ok()?,
                usage: d3d11::USAGE_IMMUTABLE,
                bind_flags,
                ..Default::default()
            },
            Some(&d3d11::SubresourceData {
                data: data.as_ptr(),
                ..Default::default()
            }),
        )
    }
    .map(Owned)
}

/// Called only in the verified immediate native submission callback.
/// Every failure before DrawIndexed leaves the original command intact.
pub(super) unsafe fn submit(ctx: Com, candidate: &Candidate, targets: [usize; 2]) -> Option<()> {
    if !wanted(candidate.rect) || mapped_track::view_extent(candidate.view).is_none() {
        return None;
    }
    unsafe { draw_bridge(ctx, candidate, targets)? };
    DONE.with_borrow_mut(|done| {
        if let Some((_, n)) = done.iter_mut().find(|(r, _)| *r == candidate.rect) {
            *n += 1;
        } else {
            done.push((candidate.rect, 1));
        }
    });
    Some(())
}

pub(super) unsafe fn draw_bridge(
    ctx: Com,
    candidate: &Candidate,
    targets: [usize; 2],
) -> Option<()> {
    let (num, [vp]) = unsafe { ctx.rs_get_viewports() };
    if num != 1
        || vp.top_left_x != 0.0
        || vp.top_left_y != 0.0
        || !(1.0..=16384.0).contains(&vp.width)
        || !(1.0..=16384.0).contains(&vp.height)
        || vp.width.fract() != 0.0
        || vp.height.fract() != 0.0
        || vp.min_depth != 0.0
        || vp.max_depth != 1.0
        || unsafe { ctx.ia_get_topology() } != d3d11::TOPOLOGY_TRIANGLES
    {
        return None;
    }

    let (rt, depth) = unsafe { ctx.om_get_render_targets() };
    let (rt, depth) = (Owned(rt), Owned(depth));
    if rt.0.is_null() || depth.0.is_null() || [rt.0.0 as usize, depth.0.0 as usize] != targets {
        return None;
    }
    let ps = Owned(unsafe { ctx.ps_get_shader() });
    if ps.0.is_null() {
        return None;
    }

    let rows = candidate
        .projection
        .clip_rows(vp.width as u32, vp.height as u32)?;
    let cb_bytes: Vec<_> = rows
        .into_iter()
        .flatten()
        .flat_map(f32::to_le_bytes)
        .collect();
    let dev = Owned(unsafe { ctx.context_device() });
    if dev.0.is_null() {
        return None;
    }
    GPU.with_borrow_mut(|slot| {
        let rebuild = !slot.as_ref().is_some_and(|gpu| gpu.device.0 == dev.0
            && Arc::ptr_eq(&gpu.image, &candidate.upload));
        if rebuild {
            *slot = Some(GpuWorld::new(dev, Arc::clone(&candidate.upload))?);
            if candidate.view != 0 {
                crate::log::info(format!("stock vertex preview: GPU buffers resident view={} vertex_bytes={} index_bytes={}",
                    candidate.view, candidate.upload.vertices.len(), candidate.upload.indices.len()));
            }
        }
        let gpu = slot.as_mut()?;
        gpu.update_camera(ctx, cb_bytes.as_slice().try_into().ok()?)?;
        unsafe { gpu.draw(ctx, candidate) }
    })
}

#[cfg(test)]
pub(super) unsafe fn draw_cached_order_test(
    ctx: Com,
    candidate: &Candidate,
    merged: bool,
) -> Option<()> {
    use nfs5_custom_tracks_core::static_batch::{OrderedRun, Push, RunKey};
    let second = candidate.vertices.end..candidate.vertices.end.checked_add(3)?;
    GPU.with_borrow(|slot| {
        let gpu = slot.as_ref()?;
        if !Arc::ptr_eq(&gpu.image, &candidate.upload) {
            return None;
        }
        let bytes = candidate
            .upload
            .indices
            .get(candidate.indices.start.checked_mul(2)?..candidate.indices.end.checked_mul(2)?)?;
        let local: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_le_bytes(b))
            .collect();
        if !merged {
            unsafe {
                gpu.draw(ctx, candidate)?;
                gpu.draw_indexed_variant(
                    ctx,
                    gpu.ib.0,
                    d3d11::format::R16_UINT,
                    local.len().try_into().ok()?,
                    candidate.indices.start.try_into().ok()?,
                    second.start.try_into().ok()?,
                )?;
            }
            return Some(());
        }
        let token = 1u64.try_into().ok()?;
        let key = RunKey {
            mapping: token,
            pass: token,
            material: token,
            target: token,
        };
        let mut batch = OrderedRun::new(6)?;
        if batch.push(key, candidate.vertices.clone(), &local) != Push::Queued
            || batch.push(key, second, &local) != Push::Queued
        {
            return None;
        }
        let mut result = None;
        batch.drain(|_, indices| {
            let bytes: Vec<_> = indices.iter().copied().flat_map(u32::to_le_bytes).collect();
            let Some(buffer) = immutable(gpu.device.0, &bytes, d3d11::BIND_INDEX_BUFFER) else {
                return;
            };
            result = unsafe {
                gpu.draw_indexed_variant(
                    ctx,
                    buffer.0,
                    d3d11::format::R32_UINT,
                    indices.len() as u32,
                    0,
                    0,
                )
            };
        });
        result
    })
}

struct GpuWorld {
    device: Owned,
    image: Arc<UploadImage>,
    layout: Owned,
    vs: Owned,
    vb: Owned,
    ib: Owned,
    cb: Owned,
    rows: Option<[u8; 64]>,
}
impl GpuWorld {
    fn new(dev: Owned, image: Arc<UploadImage>) -> Option<Self> {
        let code = shader::stock_vertex().ok()?;
        let layout = [
            (
                shader::SEMANTIC_POSITION,
                d3d11::format::R32G32B32A32_FLOAT,
                0,
            ),
            (shader::SEMANTIC_UV0, d3d11::format::R32G32_FLOAT, 16),
            (shader::SEMANTIC_DIFFUSE, d3d11::format::B8G8R8A8_UNORM, 24),
        ]
        .map(|(name, format, offset)| d3d11::InputElement {
            semantic_name: name.as_ptr(),
            format,
            aligned_byte_offset: offset,
            ..Default::default()
        });
        let layout = Owned(unsafe { dev.0.create_input_layout(&layout, &code) }?);
        let vs = Owned(unsafe { dev.0.create_vertex_shader(&code) }?);
        let vb = immutable(dev.0, &image.vertices, d3d11::BIND_VERTEX_BUFFER)?;
        let ib = immutable(dev.0, &image.indices, d3d11::BIND_INDEX_BUFFER)?;
        let cb = Owned(unsafe {
            dev.0.create_buffer(
                &d3d11::BufferDesc {
                    byte_width: 64,
                    usage: d3d11::USAGE_DYNAMIC,
                    bind_flags: d3d11::BIND_CONSTANT_BUFFER,
                    cpu_access_flags: d3d11::CPU_ACCESS_WRITE,
                    ..Default::default()
                },
                None,
            )
        }?);
        Some(Self {
            device: dev,
            image,
            layout,
            vs,
            vb,
            ib,
            cb,
            rows: None,
        })
    }

    fn update_camera(&mut self, ctx: Com, rows: [u8; 64]) -> Option<()> {
        if self.rows == Some(rows) {
            return Some(());
        }
        let mapped = unsafe { ctx.map(self.cb.0, 0, d3d11::MAP_WRITE_DISCARD) }?;
        if mapped.data.is_null() {
            unsafe { ctx.unmap(self.cb.0, 0) };
            return None;
        }
        unsafe {
            core::ptr::copy_nonoverlapping(rows.as_ptr(), mapped.data, rows.len());
            ctx.unmap(self.cb.0, 0);
        }
        self.rows = Some(rows);
        Some(())
    }

    unsafe fn draw(&self, ctx: Com, candidate: &Candidate) -> Option<()> {
        let count = u32::try_from(candidate.indices.len()).ok()?;
        let first = u32::try_from(candidate.indices.start).ok()?;
        let base = i32::try_from(candidate.vertices.start).ok()?;
        unsafe {
            self.draw_indexed_variant(ctx, self.ib.0, d3d11::format::R16_UINT, count, first, base)
        }
    }

    unsafe fn draw_indexed_variant(
        &self,
        ctx: Com,
        indices: Com,
        index_format: u32,
        count: u32,
        first: u32,
        base: i32,
    ) -> Option<()> {
        unsafe {
            let old_layout = Owned(ctx.ia_get_input_layout());
            let (old_vb, stride, v_off) = ctx.ia_get_vertex_buffer();
            let (old_ib, format, i_off) = ctx.ia_get_index_buffer();
            let old_vb = Owned(old_vb);
            let old_ib = Owned(old_ib);
            let old_vs = Owned(ctx.vs_get_shader());
            let old_cb = Owned(ctx.vs_get_constant_buffer());
            if old_vs.0.is_null() || old_layout.0.is_null() {
                return None;
            }
            ctx.ia_set_input_layout(self.layout.0);
            ctx.ia_set_vertex_buffer(self.vb.0, 28, 0);
            ctx.ia_set_index_buffer(indices, index_format, 0);
            ctx.vs_set_shader(self.vs.0);
            ctx.vs_set_constant_buffer(self.cb.0);
            ctx.draw_indexed(count, first, base);
            ctx.vs_set_constant_buffer(old_cb.0);
            ctx.vs_set_shader(old_vs.0);
            ctx.ia_set_index_buffer(old_ib.0, format, i_off);
            ctx.ia_set_vertex_buffer(old_vb.0, stride, v_off);
            ctx.ia_set_input_layout(old_layout.0);
        }
        Some(())
    }
}
