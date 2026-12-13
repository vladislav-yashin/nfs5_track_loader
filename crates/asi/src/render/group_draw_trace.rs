//! Observe the dominant triangle route without changing any draws.
use core::{cell::Cell, ffi::c_void};
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering::Relaxed},
};

use super::{
    indexed_draw::CachedRemap,
    mapped_track, native_append, pass_trace, pre_gather, target_trace,
    transform_trace::{self, GroupObserver},
};
use crate::{iat, log, patch};
use nfs5_custom_tracks_core::static_world::GroupVisibility;

const PARENT_CALL: usize = 0x0053_F70F;
const PARENT: usize = 0x0054_3AE0;
const DRAW_CALL: usize = 0x0054_49FA;
const DRAW_SLOT: usize = 0x006B_D9AC;
const MAX_RECTS: usize = 8;
const PER_RECT: usize = 16;
const MAX_CORNERS: usize = 96 * 3;
const LIMIT: u32 = (MAX_RECTS * PER_RECT) as u32;
type Parent = unsafe extern "thiscall" fn(*mut c_void, u32, u32, u32, u32, u32, u32);
type Draw = unsafe extern "system" fn(i32, *const u8, *const i32);

struct Source {
    view: u64,
    offset: usize,
    bytes: [u8; 16],
}

struct Scope {
    owner: usize,
    clip_id: u32,
    rect: [i32; 4],
    sources: [Option<Source>; 3],
    counts: [u32; 3],
    projection: Option<ProjectionWitness>,
    forecast: Option<(GroupVisibility, target_trace::TargetBinding)>,
    detailed: bool,
}

struct Record {
    scope: Scope,
    material: u32,
    triangles: i32,
    first_indices: [i32; 3],
    binding: Option<target_trace::TargetBinding>,
    vertex_material: Option<target_trace::VertexMaterial>,
    sample: Option<StagedDraw>,
}

struct DrawData {
    material: u32,
    triangles: i32,
    first_indices: [i32; 3],
    binding: Option<target_trace::TargetBinding>,
    vertex_material: Option<target_trace::VertexMaterial>,
    sample: Option<StagedDraw>,
}

/// Values read by the native one-UV triangle route. This is diagnostic
/// evidence only: neither the camera snapshot nor the fitted relation is
/// allowed to authorize replacing or skipping a draw.
#[derive(Clone, Debug, Eq, PartialEq)]
struct ProjectionWitness {
    matrix: [u8; 64],
    projection: [u32; 6],
    offset: u32,
    flags: u32,
}

fn read_words<const N: usize>(address: usize) -> Option<[u32; N]> {
    let mut words = [0; N];
    for (i, dst) in words.iter_mut().enumerate() {
        let mut bytes = [0; 4];
        if !patch::read_bytes(address.checked_add(i * 4)?, &mut bytes) {
            return None;
        }
        *dst = u32::from_le_bytes(bytes);
    }
    Some(words)
}

impl ProjectionWitness {
    fn read(owner: usize) -> Option<Self> {
        // The native path loads six adjacent floats at +2C/+38, and a
        // separate depth term from +1180C before the projection loop.
        Some(Self {
            matrix: transform_trace::camera_words()?,
            projection: read_words(owner.checked_add(0x2c)?)?,
            offset: read_words::<1>(owner.checked_add(0x1180c)?)?[0],
            flags: read_words::<1>(owner.checked_add(0x117e4)?)?[0],
        })
    }

    fn projector(&self) -> Option<nfs5_custom_tracks_core::static_projection::StaticProjection> {
        let matrix = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let b = i * 16 + j * 4;
                f32::from_le_bytes(self.matrix[b..b + 4].try_into().unwrap())
            })
        });
        let p = self.projection.map(f32::from_bits);
        nfs5_custom_tracks_core::static_projection::StaticProjection::new(
            matrix,
            [p[0], p[1], p[2]],
            [p[3], p[4], p[5]],
            f32::from_bits(self.offset),
        )
    }
}

struct StagedDraw {
    vertices: Vec<[u32; 8]>,
    indices: Vec<i32>,
}

fn capture_staging(owner: usize, n: i32, vertices: usize, indices: usize) -> Option<StagedDraw> {
    let count = usize::try_from(n).ok()?.checked_mul(3)?;
    if count == 0 || count > MAX_CORNERS {
        return None;
    }
    let mut flags = [0; 8];
    if !patch::read_bytes(owner.checked_add(0x11824)?, &mut flags)
        || flags != [8, 0, 0, 0, 0, 0, 0, 0]
    {
        return None;
    }
    let mut v = vec![0; count * 32];
    let mut i = vec![0; count * 4];
    if !patch::read_bytes(vertices, &mut v) || !patch::read_bytes(indices, &mut i) {
        return None;
    }
    Some(StagedDraw {
        vertices: v
            .as_chunks::<32>()
            .0
            .iter()
            .map(|row| {
                std::array::from_fn(|word| {
                    u32::from_le_bytes(row[word * 4..word * 4 + 4].try_into().unwrap())
                })
            })
            .collect(),
        indices: i
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| i32::from_le_bytes(word))
            .collect(),
    })
}

struct ParentTrace {
    scope: Scope,
    record: Option<DrawData>,
    draws: u32,
    forecast_corners: Option<usize>,
    forecast_target_changed: bool,
}

thread_local! {
    static SCOPE: Cell<Option<ParentTrace>> = const { Cell::new(None) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

static SEQ: AtomicU32 = AtomicU32::new(0);
static FOUND: AtomicU32 = AtomicU32::new(0);
const MAX_FORECASTS: u32 = 4096;
static FORECASTED: AtomicU32 = AtomicU32::new(0);
static REPORT: Mutex<TraceQueue> = Mutex::new(TraceQueue {
    pending: Vec::new(),
    windows: Vec::new(),
    forecasts: Vec::new(),
});

#[derive(Default)]
struct TraceQueue {
    pending: Vec<Record>,
    windows: Vec<([i32; 4], usize)>,
    forecasts: Vec<([i32; 4], ForecastCounts)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ForecastCounts {
    interior_full: u32,
    interior_other: u32,
    exterior_zero_at_site: u32,
    exterior_called_site: u32,
    boundary: u32,
}

impl ForecastCounts {
    fn observe(&mut self, forecast: GroupVisibility, calls: u32, corners: Option<usize>) {
        match forecast {
            GroupVisibility::Interior(expected) if calls == 1 && corners == Some(expected) => {
                self.interior_full += 1;
            }
            GroupVisibility::Interior(_) => self.interior_other += 1,
            GroupVisibility::Exterior if calls == 0 => self.exterior_zero_at_site += 1,
            GroupVisibility::Exterior => self.exterior_called_site += 1,
            GroupVisibility::Boundary => self.boundary += 1,
        }
    }
}

impl TraceQueue {
    fn accepts(&self, rect: [i32; 4]) -> bool {
        self.windows.iter().find(|(r, _)| *r == rect).map_or_else(
            || self.windows.len() < MAX_RECTS,
            |(_, count)| *count < PER_RECT,
        )
    }

    fn spend(&mut self, rect: [i32; 4]) -> bool {
        if !self.accepts(rect) {
            return false;
        }
        if let Some((_, count)) = self.windows.iter_mut().find(|(r, _)| *r == rect) {
            *count += 1;
        } else {
            self.windows.push((rect, 1));
        }
        true
    }
}

unsafe extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(error: u32);
}

pub(super) unsafe fn install() {
    // If the second patch fails the draw hook only forwards.
    if let Err(e) = unsafe {
        patch::redirect_slot_call(
            DRAW_CALL,
            [0xff, 0x15, 0xac, 0xd9, 0x6b, 0],
            draw as *const () as usize,
        )
    } {
        log::warn(format!("indexed source trace draw hook unavailable: {e}"));
        return;
    }
    match unsafe { patch::redirect(PARENT_CALL, PARENT, parent as *const () as usize) } {
        Ok(_) => log::info("indexed source trace armed: observation only"),
        Err(e) => log::warn(format!("indexed source trace parent hook unavailable: {e}")),
    }
}

fn source(addr: u32) -> Option<Source> {
    let addr = addr as usize;
    let (base, kind) = iat::allocation_info(addr)?;
    let (view, offset) = mapped_track::sample(base, addr, 16, kind)?;
    let mut bytes = [0; 16];
    patch::read_bytes(addr, &mut bytes).then_some(Source {
        view,
        offset,
        bytes,
    })
}

fn scope(owner: usize, args: [u32; 6]) -> Option<Scope> {
    let clip_id = pass_trace::SEQUENCE.load(Relaxed);
    let rect = pass_trace::lookup(clip_id)?;
    let detailed =
        super::stock_preview::wanted(rect) || REPORT.try_lock().is_ok_and(|q| q.accepts(rect));
    if FORECASTED.load(Relaxed) >= MAX_FORECASTS && !detailed {
        return None;
    }
    // Keep byte-level capture for the small detailed audit, but do
    // not call VirtualQuery or copy mapped bytes for a visibility-only
    // sample: its inputs are looked up in the immutable package image.
    let sources = if detailed {
        [source(args[0]), source(args[1]), source(args[2])]
    } else {
        [None, None, None]
    };
    let origins = if detailed {
        match (&sources[0], &sources[2]) {
            (Some(df), Some(uv)) if df.view == uv.view => {
                let offsets = [df.offset, uv.offset];
                (mapped_track::pair(args[0], args[2], 16) == Some((df.view, offsets)))
                    .then_some((df.view, offsets))
            }
            _ => None,
        }
    } else {
        mapped_track::pair(args[0], args[2], 16)
    };
    if (origins.is_none() && sources.iter().all(Option::is_none))
        || pass_trace::SEQUENCE.load(Relaxed) != clip_id
    {
        return None;
    }
    let projection = ProjectionWitness::read(owner);
    let forecast = (|| {
        if FORECASTED.load(Relaxed) >= MAX_FORECASTS {
            return None;
        }
        let w = projection.as_ref()?;
        if w.flags != 0x148 || args[1] != 0 {
            return None;
        }
        let (view, offsets) = origins?;
        let target = target_trace::current()?;
        if target.count != 1 || target.color == 0 || target.depth == 0 {
            return None;
        }
        let viewport = target_trace::viewport_extent()?;
        let [l, t, r, b] = rect;
        let visibility = super::stock_preview::forecast_visibility(
            view,
            offsets,
            [
                l.try_into().ok()?,
                t.try_into().ok()?,
                r.try_into().ok()?,
                b.try_into().ok()?,
            ],
            viewport,
            w.projector()?,
        )?;
        (target_trace::current() == Some(target) && pass_trace::SEQUENCE.load(Relaxed) == clip_id)
            .then_some((visibility, target))
    })();
    if forecast.is_none() && !detailed {
        return None;
    }
    Some(Scope {
        owner,
        clip_id,
        rect,
        sources,
        counts: [args[3], args[4], args[5]],
        projection,
        forecast,
        detailed,
    })
}

unsafe extern "thiscall" fn parent(
    this: *mut c_void,
    a: u32,
    b: u32,
    c: u32,
    d: u32,
    e: u32,
    f: u32,
) {
    let native: Parent = unsafe { core::mem::transmute(PARENT) };
    let before = unsafe { GetLastError() };
    let depth = DEPTH.with(|v| {
        let old = v.get();
        v.set(old + 1);
        old
    });
    let before_append = super::stock_preview::before_append();
    let observe = depth == 0
        && pre_gather::package_sampling()
        && SEQ.fetch_add(1, Relaxed) & if before_append { 255 } else { 4095 } == 0
        && (FORECASTED.load(Relaxed) < MAX_FORECASTS
            || FOUND.load(Relaxed) < LIMIT
            || pass_trace::lookup(pass_trace::SEQUENCE.load(Relaxed))
                .is_some_and(super::stock_preview::wanted));
    if observe && let Some(s) = scope(this as usize, [a, b, c, d, e, f]) {
        SCOPE.with(|v| {
            v.set(Some(ParentTrace {
                scope: s,
                record: None,
                draws: 0,
                forecast_corners: None,
                forecast_target_changed: false,
            }))
        });
    }
    unsafe {
        SetLastError(before);
        native(this, a, b, c, d, e, f)
    };
    let after = unsafe { GetLastError() };
    if depth == 0
        && let Some(s) = SCOPE.with(Cell::take)
    {
        record_parent(s);
    }
    DEPTH.with(|v| v.set(depth));
    unsafe { SetLastError(after) };
}

fn record_parent(s: ParentTrace) {
    let Ok(mut q) = REPORT.try_lock() else { return };
    if let Some((forecast, target)) = s.scope.forecast
        && FORECASTED.load(Relaxed) < MAX_FORECASTS
        && !s.forecast_target_changed
        && target_trace::current() == Some(target)
        && pass_trace::SEQUENCE.load(Relaxed) == s.scope.clip_id
    {
        let rect = s.scope.rect;
        let index = q.forecasts.iter().position(|(r, _)| *r == rect);
        let counts = match index {
            Some(i) => Some(&mut q.forecasts[i].1),
            None if q.forecasts.len() < MAX_RECTS => {
                q.forecasts.push((rect, ForecastCounts::default()));
                q.forecasts.last_mut().map(|(_, counts)| counts)
            }
            None => None,
        };
        if let Some(counts) = counts {
            counts.observe(forecast, s.draws, s.forecast_corners);
            FORECASTED.fetch_add(1, Relaxed);
        }
    }
    if s.draws == 1
        && let Some(DrawData {
            material,
            triangles,
            first_indices,
            binding,
            vertex_material,
            sample,
        }) = s.record
        && FOUND.load(Relaxed) < LIMIT
        && q.spend(s.scope.rect)
    {
        q.pending.push(Record {
            scope: s.scope,
            material,
            triangles,
            first_indices,
            binding,
            vertex_material,
            sample,
        });
        FOUND.fetch_add(1, Relaxed);
    }
}

unsafe extern "system" fn draw(n: i32, v: *const u8, i: *const i32) {
    let entry = unsafe { patch::read_u32(DRAW_SLOT) } as usize;
    let native: Draw = unsafe { core::mem::transmute(entry) };
    let mut marker = None;
    if DEPTH.with(Cell::get) == 1 {
        let before = unsafe { GetLastError() };
        SCOPE.with(|slot| {
            let Some(mut trace) = slot.take() else { return };
            trace.draws += 1;
            if let Some((_, target)) = trace.scope.forecast {
                if target_trace::current() == Some(target)
                    && pass_trace::SEQUENCE.load(Relaxed) == trace.scope.clip_id
                {
                    trace.forecast_corners = usize::try_from(n).ok().and_then(|n| n.checked_mul(3));
                } else {
                    trace.forecast_target_changed = true;
                }
            }
            if !trace.scope.detailed {
                slot.set(Some(trace));
                return;
            }
            let owner = trace.scope.owner;
            if trace.draws == 1
                && n > 0
                && pass_trace::SEQUENCE.load(Relaxed) == trace.scope.clip_id
                && owner.checked_add(0x10034) == Some(i as usize)
                && owner.checked_add(0x434) == Some(v as usize)
            {
                let mut m = [0; 4];
                let mut ix = [0; 12];
                if patch::read_bytes(owner + 0x1c, &mut m) && patch::read_bytes(i as usize, &mut ix)
                {
                    let indices = std::array::from_fn(|j| {
                        i32::from_le_bytes(ix[j * 4..j * 4 + 4].try_into().unwrap())
                    });
                    let binding = target_trace::current();
                    trace.record = Some(DrawData {
                        material: u32::from_le_bytes(m),
                        triangles: n,
                        first_indices: indices,
                        binding,
                        vertex_material: binding
                            .and_then(|t| target_trace::vertex_material(entry, t)),
                        sample: match (&trace.scope.sources[0], &trace.scope.sources[2]) {
                            (Some(df), Some(uv)) if df.view == uv.view => {
                                capture_staging(owner, n, v as usize, i as usize)
                            }
                            _ => None,
                        },
                    });
                }
            }
            if let Some(record) = &trace.record
                && trace.draws == 1
                && trace.scope.sources[1].is_none()
                && record.first_indices == [0, 1, 2]
                && let (Some(target), Some(state), Some(sample)) = (
                    record.binding,
                    record.vertex_material,
                    record.sample.as_ref(),
                )
                && !state.dual_uv
                && !state.pending_state
                && state.depth_bias == 0.0
                && let Some(cursor) = target_trace::queue_cursor(target.context)
                && let Some(first) = sample.vertices.first()
            {
                let position = std::array::from_fn(|j| first[j / 4].to_le_bytes()[j % 4]);
                let preview = (|| {
                    if state.force_white || state.fog {
                        return None;
                    }
                    let (Some(df), Some(uv)) = (&trace.scope.sources[0], &trace.scope.sources[2])
                    else {
                        return None;
                    };
                    let projection = trace.scope.projection.as_ref()?;
                    if df.view != uv.view || projection.flags != 0x148 {
                        return None;
                    }
                    super::stock_preview::candidate(
                        df.view,
                        [df.offset, uv.offset],
                        trace.scope.rect,
                        projection.projector()?,
                        &sample.vertices,
                        &sample.indices,
                    )
                })();
                marker = Some((
                    cursor,
                    target,
                    trace.scope.clip_id,
                    record.material,
                    sample.indices.len(),
                    position,
                    preview,
                ));
            }
            slot.set(Some(trace));
        });
        unsafe { SetLastError(before) };
    }
    if let Some((cursor, target, clip, _, _, _, Some(preview))) = &marker
        && super::stock_preview::before_append()
    {
        let error = unsafe { GetLastError() };
        let submitted =
            unsafe { target_trace::try_before_append(entry, *cursor, *target, *clip, preview) };
        unsafe { SetLastError(error) };
        if submitted {
            return;
        }
    }
    unsafe { native(n, v, i) };
    if let Some((cursor, target, clip, material, count, position, preview)) = marker {
        let after = unsafe { GetLastError() };
        target_trace::mark_submission(cursor, target, (clip, material), count, position, preview);
        unsafe { SetLastError(after) };
    }
}

/// Compare the complete re-expanded index stream in the reporter, not in
/// the render loop. The comparison models the same one-UV/no-fog append
/// rule for both sides; no live queue, render state or draw is modified.
fn verify_projection(
    image: &[u8],
    group: &nfs5_custom_tracks_core::track_primitives::PackageGroup,
    row: &Record,
    sample: &StagedDraw,
) {
    let Some(w) = &row.scope.projection else {
        return;
    };
    let n = sample.indices.len();
    if n != group.geometry.indices.len()
        || !sample
            .indices
            .iter()
            .enumerate()
            .all(|(i, &x)| x == i as i32)
    {
        return;
    }
    let from_file = |at: usize| {
        let bytes = image.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let p = w.projection.map(|u| f64::from(f32::from_bits(u)));
    let bias = f64::from(f32::from_bits(w.offset));
    let mut checked = 0;
    let Some(projector) = w.projector() else {
        return;
    };
    let mut worst = [0.0f64; 4];
    let mut secondary_words = std::collections::BTreeSet::new();
    let mut uv_matches = 0;
    let mut diffuse_matches = 0;
    let mut first = None;
    for (&i, native) in group.geometry.indices.iter().zip(&sample.vertices) {
        let c = group.geometry.corners[usize::from(i)];
        let Some(at) = group.position_start.checked_add(c.position) else {
            continue;
        };
        let Some(uv) = group.uv_start.checked_add(c.uv) else {
            continue;
        };
        let Some(source) = (|| {
            Some([
                from_file(at)?,
                from_file(at.checked_add(4)?)?,
                from_file(at.checked_add(8)?)?,
                from_file(at.checked_add(12)?)?,
            ])
        })() else {
            continue;
        };
        let Some(calc) = projector.staged(source.map(f32::from_bits)) else {
            continue;
        };
        let got = native.map(|u| f64::from(f32::from_bits(u)));
        if !got[..4].iter().chain(&calc).all(|x| x.is_finite()) {
            continue;
        }
        for k in 0..4 {
            worst[k] = worst[k].max((got[k] - calc[k]).abs());
        }
        if first.is_none() {
            first = Some(([got[0], got[1], got[2], got[3]], calc));
        }
        checked += 1;
        uv_matches += usize::from(
            from_file(uv) == Some(native[6])
                && uv.checked_add(4).and_then(from_file) == Some(native[7]),
        );
        secondary_words.insert(native[5]);
        diffuse_matches += usize::from(c.diffuse == native[4]);
    }
    log::info(format!(
        "early projection witness: clip={} rect={:?} group={:08x} flags={:08x} coefficients={p:?} bias={bias} corners={checked}/{n} uv={uv_matches} diffuse={diffuse_matches} secondary_words={secondary_words:08x?} max_error={worst:?} first={first:?}",
        row.scope.clip_id, row.scope.rect, group.primitive_offset, w.flags
    ));
}

fn compare(groups: &mut GroupObserver, row: &Record) -> (&'static str, usize, usize) {
    let (Some(df), Some(uv), Some(sample)) =
        (&row.scope.sources[0], &row.scope.sources[2], &row.sample)
    else {
        return ("no-sample", 0, 0);
    };
    if df.view != uv.view {
        return ("mixed-views", 0, 0);
    }
    let n = sample.indices.len();
    let Some((image, group)) =
        groups.lookup_draw(df.view, (df.offset, df.bytes), (uv.offset, uv.bytes), n)
    else {
        return ("group-unmatched", 0, 0);
    };
    super::stock_preview::prepare(df.view, image);
    verify_projection(image, group, row, sample);
    let Some(remap) = CachedRemap::new(&group.geometry) else {
        return ("invalid-remap", 0, 0);
    };
    if group.geometry.corners.len() == n {
        return ("nothing-to-reuse", 0, 0);
    }

    let mut compact = vec![[0; 10]; n];
    let mut remapped = vec![0; n];
    let mut expanded = vec![[0; 10]; n];
    let mut native_indices = vec![0; n];
    let state = native_append::AppendState {
        words: 8,
        depth_bias: 0.0,
        force_white: false,
        fog_table: None,
    };
    let Some((unique, _)) = remap.write_native(
        &sample.vertices,
        &sample.indices,
        state.depth_bias,
        state.force_white,
        0,
        (&mut compact, &mut remapped),
    ) else {
        return ("not-straight-through", 0, 0);
    };
    if native_append::append(
        sample.vertices.as_flattened(),
        &sample.indices,
        state,
        &mut expanded,
        &mut native_indices,
        0,
    )
    .is_none()
    {
        return ("invalid-native", 0, 0);
    }
    if remapped.into_iter().zip(expanded).all(|(ix, native)| {
        compact.get(..unique).and_then(|v| v.get(usize::from(ix))) == Some(&native)
    }) {
        ("exact", n, unique)
    } else {
        ("different", n, unique)
    }
}

pub(super) fn report(groups: &mut GroupObserver) {
    let (rows, forecasts) = if let Ok(mut q) = REPORT.try_lock() {
        (
            core::mem::take(&mut q.pending),
            core::mem::take(&mut q.forecasts),
        )
    } else {
        return;
    };
    for (rect, counts) in forecasts {
        log::info(format!(
            "early visibility witness: rect={rect:?} {counts:?}; native draws unchanged"
        ));
    }
    for r in rows {
        let (remap, corners, unique) = compare(groups, &r);
        let sources = r
            .scope
            .sources
            .map(|source| source.map(|s| (s.view, s.offset, s.bytes)));
        log::info(format!(
            "indexed source draw: clip={} rect={:?} early_forecast={:?} sources={sources:?} counts={:?} material_descriptor={:08x} triangles={} first_indices={:?} target={:?} vertex_material={:?} remap={remap} corners={corners} unique_vertices={unique}",
            r.scope.clip_id,
            r.scope.rect,
            r.scope.forecast.map(|(forecast, _)| forecast),
            r.scope.counts,
            r.material,
            r.triangles,
            r.first_indices,
            r.binding.map(|t| (t.context, t.color, t.depth, t.count)),
            r.vertex_material
        ));
    }
}

#[cfg(test)]
#[test]
fn draw_budget_keeps_late_mirror_separate() {
    let mut trace = TraceQueue::default();
    let main = [0, 0, 2560, 1440];
    let mirror = [918, 0, 1638, 252];
    for _ in 0..PER_RECT {
        assert!(trace.spend(main));
    }
    assert!(!trace.spend(main));
    assert!(trace.spend(mirror));
}

#[cfg(test)]
#[test]
fn visibility_forecast_counts_reject_incomplete_and_missing_native_draws() {
    let mut counts = ForecastCounts::default();
    for (forecast, draws, corners) in [
        (GroupVisibility::Interior(12), 1, Some(12)),
        (GroupVisibility::Interior(12), 1, Some(9)),
        (GroupVisibility::Interior(12), 0, None),
        (GroupVisibility::Interior(12), 2, Some(12)),
        (GroupVisibility::Exterior, 0, None),
        (GroupVisibility::Exterior, 1, None),
        (GroupVisibility::Boundary, 1, Some(12)),
    ] {
        counts.observe(forecast, draws, corners);
    }
    assert_eq!(
        counts,
        ForecastCounts {
            interior_full: 1,
            interior_other: 3,
            exterior_zero_at_site: 1,
            exterior_called_site: 1,
            boundary: 1,
        }
    );
}
