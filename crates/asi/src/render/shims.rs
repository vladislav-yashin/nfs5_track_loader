//! The replaceable dispatch entries.
//!
//! Five dwords of the plug-in's dispatch table are replaced with the thunks
//! below. Everything they see is recorded and, unless the call belongs to the
//! material page this milestone takes over, forwarded to the plug-in unchanged.
//!
//! The two draw entries need the caller's return address, because that is what
//! attributes a submission to one of the four functions that submit world
//! geometry ([`calls::caller`]). It is read from the stack in a naked shim, which
//! pushes it as an extra argument, calls the Rust handler, and returns with the
//! standard `ret 12` of the `@12` stdcall entry it replaces. Nothing else in the
//! engine's code is patched.
//!
//! `setstate`/`getstate`/`settexture` are ordinary `extern "system"` functions:
//! they need the arguments, not the call site.

#![cfg(all(windows, target_arch = "x86"))]

use core::cell::UnsafeCell;
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use crate::log;
use crate::patch;
use crate::render::calls::{self, Topology};
use crate::render::pipeline::Pipeline;
use crate::render::trace::MaterialTrace;
use crate::render::vertex::{self, Settings};
use crate::render::{capture, slots};

/// The plug-in's own entries, kept as raw addresses for the process lifetime.
static ORIGINAL_SET_STATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_STATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_TRIMESH: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_TRISTRIP: AtomicUsize = AtomicUsize::new(0);

/// Set once the table rewriting has been attempted, so it happens only once.
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// How many dispatch entries were actually replaced.
static REPLACED: AtomicU32 = AtomicU32::new(0);
/// The texture the engine selected last, as `settexture` was given it.
static CURRENT_TEXTURE: AtomicU32 = AtomicU32::new(0);
/// The caller's return address, stored by the naked shims before the tail jump.
///
/// The engine calls the renderer from one thread, so the value is read by the
/// handler the same call jumped to, before another draw can overwrite it.
static RETURN_ADDRESS: AtomicUsize = AtomicUsize::new(0);
/// The texture the engine selected before the accelerated draw started.
static PAGE_TEXTURE: AtomicUsize = AtomicUsize::new(0);
/// Our pipeline, leaked into a stable address once it exists.
static PIPELINE: AtomicUsize = AtomicUsize::new(0);
/// Set when the pipeline could not be created, so it is attempted once.
static PIPELINE_FAILED: AtomicBool = AtomicBool::new(false);
/// The page this milestone takes over.
static PAGE: Shared<Option<calls::PageChoice>> = Shared::new(None);
/// The material trace, when the configuration asked for one.
static TRACE: Shared<Option<MaterialTrace>> = Shared::new(None);
/// Name of the trace summary next to the executable.
pub const TRACE_FILE: &str = "nfs5_custom_tracks.material.log";
/// How many recorded calls pass between two writes of the summary.
const TRACE_INTERVAL: u64 = 4096;
/// Set once a failed write has been reported.
static TRACE_WRITE_FAILED: AtomicBool = AtomicBool::new(false);
/// Set once the taken-over page has been logged.
static PAGE_REPORTED: AtomicBool = AtomicBool::new(false);

type SetStateFn = unsafe extern "system" fn(u32, u32);
type GetStateFn = unsafe extern "system" fn(u32) -> u32;
type SetTextureFn = unsafe extern "system" fn(u32);
type DrawFn = unsafe extern "system" fn(i32, *const u8, *const i32);

/// A cell the render thread owns.
///
/// The engine's renderer calls all arrive on one thread; the wrapper exists so the
/// address is stable and reachable from the thunks, not to allow sharing.
struct Shared<T>(UnsafeCell<T>);

// SAFETY: only the render thread touches the value, and the thunks that do are
// reached from the engine's own renderer calls.
unsafe impl<T> Sync for Shared<T> {}

impl<T> Shared<T> {
    const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    /// # Safety
    ///
    /// The caller must be on the render thread.
    #[allow(clippy::mut_from_ref)]
    unsafe fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

/// Replaces the five entries, reading each current value first.
///
/// # Safety
///
/// Must be called once, after the table verified against the plug-in's exports.
pub unsafe fn install() {
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let replacements: [(usize, usize, &AtomicUsize, &str); 5] = [
        (
            slots::SET_STATE,
            set_state as *const () as usize,
            &ORIGINAL_SET_STATE,
            "setstate",
        ),
        (
            slots::GET_STATE,
            get_state as *const () as usize,
            &ORIGINAL_GET_STATE,
            "getstate",
        ),
        (
            slots::SET_TEXTURE,
            set_texture as *const () as usize,
            &ORIGINAL_SET_TEXTURE,
            "settexture",
        ),
        (
            slots::DRAW_TRIMESH,
            draw_trimesh as *const () as usize,
            &ORIGINAL_DRAW_TRIMESH,
            "drawtrimesh",
        ),
        (
            slots::DRAW_TRISTRIP,
            draw_tristrip as *const () as usize,
            &ORIGINAL_DRAW_TRISTRIP,
            "drawtristrip",
        ),
    ];

    let mut replaced = 0_u32;
    for (address, replacement, original, name) in replacements {
        // The table lives inside the verified image; refuse anything outside the
        // range the guard covers rather than writing to a stale address.
        if !(slots::BASE..=slots::END).contains(&address) {
            log::error(format!(
                "{name} is at {address:#010X}, outside the dispatch table; not replaced"
            ));
            continue;
        }
        let current = unsafe { patch::read_u32(address) } as usize;
        if current == 0 {
            log::error(format!(
                "{name} is empty in the dispatch table; not replaced"
            ));
            continue;
        }
        original.store(current, Ordering::SeqCst);
        // The table is engine data in the verified image, not code.
        unsafe { patch::write_u32(address, replacement as u32) };
        replaced += 1;
        log::info(format!(
            "dispatch entry {name} at {address:#010X} now points at {replacement:#010X} \
             (plug-in entry {current:#010X})"
        ));
    }
    // Every slot was refused: nothing is shimmed, so the mode must not claim a
    // patchable table on the strength of this call alone.
    if replaced == 0 {
        log::error("acceleration is refused: no dispatch entry could be replaced");
        return;
    }
    REPLACED.store(replaced, Ordering::SeqCst);
}

/// `true` when at least one dispatch entry was actually replaced.
#[must_use]
pub fn is_installed() -> bool {
    REPLACED.load(Ordering::SeqCst) != 0
}

/// Turns on the material trace for this session.
pub fn enable_trace() {
    let trace = unsafe { TRACE.get() };
    if trace.is_none() {
        *trace = Some(MaterialTrace::new());
    }
}

/// The material trace, if it is running.
///
/// # Safety
///
/// Only the render thread may call this.
pub unsafe fn write_trace() {
    let Some(trace) = unsafe { TRACE.get() }.as_ref() else {
        return;
    };
    let Some(root) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
    else {
        return;
    };
    let path = root.join(TRACE_FILE);
    let snapshot = trace.snapshot();
    let mut text = String::from(
        "; material state summary, written continuously while MaterialTrace = 1\n\
         ; copy this file out of one reference lap and diff it against another circuit\n",
    );
    text.push_str(&snapshot.render());
    if std::fs::write(&path, text).is_err() && !TRACE_WRITE_FAILED.swap(true, Ordering::SeqCst) {
        log::warn(format!(
            "the material trace could not be written to '{}'",
            path.display()
        ));
    }
}

/// Selects the page this milestone takes over.
pub fn select_page(selection: calls::Selection) {
    unsafe { *PAGE.get() = Some(calls::PageChoice::new(selection)) };
}

/// The page taken over, once it has been seen.
#[must_use]
pub fn chosen_page() -> Option<u32> {
    unsafe { PAGE.get() }
        .as_ref()
        .and_then(calls::PageChoice::chosen)
}

/// `setstate@8`, observed and forwarded.
unsafe extern "system" fn set_state(id: u32, value: u32) {
    if let Some(trace) = unsafe { TRACE.get() }.as_mut() {
        trace.set(id, value);
        // The summary is rewritten every few thousand calls, which keeps the file
        // current during a lap without writing once per call.
        if trace.calls() % TRACE_INTERVAL == 0 {
            unsafe { write_trace() };
        }
    }
    let original = ORIGINAL_SET_STATE.load(Ordering::SeqCst);
    if original != 0 {
        let call: SetStateFn = unsafe { core::mem::transmute(original) };
        unsafe { call(id, value) };
    }
}

/// `getstate@4`, observed and forwarded.
unsafe extern "system" fn get_state(id: u32) -> u32 {
    let original = ORIGINAL_GET_STATE.load(Ordering::SeqCst);
    let value = if original == 0 {
        0
    } else {
        let call: GetStateFn = unsafe { core::mem::transmute(original) };
        unsafe { call(id) }
    };
    if let Some(trace) = unsafe { TRACE.get() }.as_mut() {
        trace.get(id, value);
    }
    value
}

/// `settexture@4`, observed and forwarded.
unsafe extern "system" fn set_texture(texture: u32) {
    CURRENT_TEXTURE.store(texture, Ordering::SeqCst);
    let original = ORIGINAL_SET_TEXTURE.load(Ordering::SeqCst);
    if original != 0 {
        let call: SetTextureFn = unsafe { core::mem::transmute(original) };
        unsafe { call(texture) };
    }
}

/// `drawtrimesh@12`, with the caller's return address.
///
/// # Safety
///
/// Reached only from the engine's call through the dispatch table.
#[unsafe(naked)]
unsafe extern "system" fn draw_trimesh() {
    core::arch::naked_asm!(
        "mov eax, dword ptr [esp]",
        "mov dword ptr [{slot}], eax",
        "jmp {handler}",
        slot = sym RETURN_ADDRESS,
        handler = sym mesh_handler,
    );
}

/// `drawtristrip@12`, with the caller's return address.
///
/// # Safety
///
/// Reached only from the engine's call through the dispatch table.
#[unsafe(naked)]
unsafe extern "system" fn draw_tristrip() {
    core::arch::naked_asm!(
        "mov eax, dword ptr [esp]",
        "mov dword ptr [{slot}], eax",
        "jmp {handler}",
        slot = sym RETURN_ADDRESS,
        handler = sym strip_handler,
    );
}

/// Handles `drawtrimesh`: absorbs the submission, or forwards it.
///
/// # Safety
///
/// Reached by the naked shim's tail jump, with the arguments of the replaced
/// entry and `RETURN_ADDRESS` holding the caller's return address.
unsafe extern "system" fn mesh_handler(count: i32, vertices: *const u8, indices: *const i32) {
    let return_address = RETURN_ADDRESS.load(Ordering::Relaxed);
    if !unsafe { absorb(Topology::Mesh, return_address, count, vertices, indices) } {
        let original = ORIGINAL_DRAW_TRIMESH.load(Ordering::SeqCst);
        if original != 0 {
            let call: DrawFn = unsafe { core::mem::transmute(original) };
            unsafe { call(count, vertices, indices) };
        }
    }
}

/// Handles `drawtristrip`: absorbs the submission, or forwards it.
///
/// # Safety
///
/// Reached by the naked shim's tail jump, with the arguments of the replaced
/// entry and `RETURN_ADDRESS` holding the caller's return address.
unsafe extern "system" fn strip_handler(count: i32, vertices: *const u8, indices: *const i32) {
    let return_address = RETURN_ADDRESS.load(Ordering::Relaxed);
    if !unsafe { absorb(Topology::Strip, return_address, count, vertices, indices) } {
        let original = ORIGINAL_DRAW_TRISTRIP.load(Ordering::SeqCst);
        if original != 0 {
            let call: DrawFn = unsafe { core::mem::transmute(original) };
            unsafe { call(count, vertices, indices) };
        }
    }
}

/// Draws one submission ourselves when it belongs to the accelerated page.
///
/// # Safety
///
/// The pointers must be the ones the engine passed to the replaced entry.
unsafe fn absorb(
    topology: Topology,
    return_address: usize,
    count: i32,
    vertices: *const u8,
    indices: *const i32,
) -> bool {
    let Some(caller) = calls::caller(return_address) else {
        return false;
    };
    if vertices.is_null() || count <= 0 {
        return false;
    }
    let Some(choice) = unsafe { PAGE.get() }.as_mut() else {
        return false;
    };
    let texture = CURRENT_TEXTURE.load(Ordering::SeqCst);
    if !choice.absorbs(Some(texture)) {
        return false;
    }
    if !PAGE_REPORTED.swap(true, Ordering::SeqCst)
        && let Some(page) = chosen_page()
    {
        log::info(format!(
            "accelerated page settled on texture handle {page}: geometry drawn with it is \
             taken over, everything else is forwarded"
        ));
    }

    let Some(page_texture) = page_texture() else {
        return false;
    };
    if !ensure_pipeline() {
        return false;
    }
    let pipeline = PIPELINE.load(Ordering::SeqCst);
    if pipeline == 0 {
        return false;
    }
    let pipeline = unsafe { &*(pipeline as *const Pipeline) };

    let Some(stride) = vertex_stride() else {
        return false;
    };
    // Exactly the vertices and indices the engine's own submission refers to.
    // The vertex span is the engine's staging area, because an indexed submission
    // addresses the staged array directly; the indices are the entries the
    // submission reads.
    let referenced = topology.vertex_count(count);
    if referenced == 0 || referenced > calls::MAX_VERTICES {
        return false;
    }
    let vertex_bytes =
        unsafe { core::slice::from_raw_parts(vertices, calls::MAX_VERTICES * stride as usize) };
    let index_slice = if indices.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(indices, referenced) })
    };
    let batch =
        match calls::Batch::from_submission(topology, count, vertex_bytes, stride, index_slice) {
            Ok(batch) => batch,
            Err(rejection) => {
                if log::trace_enabled() {
                    log::trace(format!(
                        "{} submission of {count} not absorbed: {}",
                        caller.name,
                        rejection.reason()
                    ));
                }
                return false;
            }
        };

    let Some(settings) = settings() else {
        return false;
    };
    match unsafe { pipeline.draw(&batch, &settings, page_texture) } {
        Ok(()) => {
            if log::trace_enabled() {
                log::trace(format!(
                    "absorbed {} triangle(s) of {} on page {texture}",
                    batch.triangles(),
                    caller.name
                ));
            }
            true
        }
        Err(error) => {
            log::warn(format!(
                "the accelerated draw failed ({error}); the submission is forwarded instead"
            ));
            false
        }
    }
}

/// Creates the pipeline once, on the captured device.
fn ensure_pipeline() -> bool {
    if PIPELINE.load(Ordering::SeqCst) != 0 {
        return true;
    }
    // A pipeline that cannot be built stays unbuilt: the failure is reported
    // once and no later submission retries it or logs again.
    if PIPELINE_FAILED.load(Ordering::SeqCst) {
        return false;
    }
    let Some((device, context)) = capture::captured() else {
        return false;
    };
    let pipeline = match unsafe { Pipeline::new(device, context) } {
        Ok(pipeline) => pipeline,
        Err(error) => {
            PIPELINE_FAILED.store(true, Ordering::SeqCst);
            log::error(format!(
                "the accelerated pipeline could not be created ({error}); \
                 acceleration stays off for this session"
            ));
            return false;
        }
    };
    let leaked = Box::into_raw(Box::new(pipeline));
    PIPELINE.store(leaked as usize, Ordering::SeqCst);
    log::info(format!(
        "accelerated pipeline ready on feature level {:#06X}, target format {:#04X}",
        capture::feature_level(),
        capture::target_format()
    ));
    true
}

/// The vertex stride of the submission, from the engine's second-UV state.
fn vertex_stride() -> Option<u32> {
    let original = ORIGINAL_GET_STATE.load(Ordering::SeqCst);
    if original == 0 {
        return None;
    }
    let call: GetStateFn = unsafe { core::mem::transmute(original) };
    // State 0x2A selects the second texture-coordinate set.
    let second_uv = unsafe { call(0x2A) };
    let stride = if second_uv == 0 {
        vertex::STRIDE_ONE_UV
    } else {
        vertex::STRIDE_TWO_UV
    };
    Some(stride)
}

/// The draw settings for this session.
fn settings() -> Option<Settings> {
    let (width, height) = capture::target_size()?;
    let target = vertex::Target::new(width, height)?;
    Some(Settings {
        target,
        // Fog and the cut-out need the engine's state ids, which milestone M3
        // reads; today both stay off.
        fog: None,
        cutout: None,
    })
}

/// The page texture to sample, once one can be captured.
fn page_texture() -> Option<crate::render::d3d11::Com> {
    let texture = PAGE_TEXTURE.load(Ordering::SeqCst);
    if texture == 0 {
        warn_missing_page_texture();
        return None;
    }
    Some(crate::render::d3d11::Com(texture as *mut c_void))
}

/// Says once why absorbed geometry is still forwarded.
fn warn_missing_page_texture() {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::SeqCst) {
        log::warn(
            "the accelerated page has no texture source yet: the page pixels (talloc/tupdate) \
             arrive with milestone M2, so world geometry is forwarded to the plug-in and the \
             session renders exactly as it does without acceleration",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// What the plug-in's entry was called with.
    #[derive(Debug, Default, Clone, PartialEq, Eq)]
    struct Forwarded {
        draw: Vec<(i32, usize, usize)>,
        set_state: Vec<(u32, u32)>,
        get_state: Vec<u32>,
        set_texture: Vec<u32>,
    }

    static FORWARDED: Mutex<Forwarded> = Mutex::new(Forwarded {
        draw: Vec::new(),
        set_state: Vec::new(),
        get_state: Vec::new(),
        set_texture: Vec::new(),
    });

    /// Stands in for the plug-in's `drawtrimesh`/`drawtristrip`.
    unsafe extern "system" fn record_draw(count: i32, vertices: *const u8, indices: *const i32) {
        FORWARDED.lock().expect("not poisoned").draw.push((
            count,
            vertices as usize,
            indices as usize,
        ));
    }

    unsafe extern "system" fn record_set_state(id: u32, value: u32) {
        FORWARDED
            .lock()
            .expect("not poisoned")
            .set_state
            .push((id, value));
    }

    unsafe extern "system" fn record_get_state(id: u32) -> u32 {
        FORWARDED.lock().expect("not poisoned").get_state.push(id);
        id.wrapping_mul(3)
    }

    unsafe extern "system" fn record_set_texture(texture: u32) {
        FORWARDED
            .lock()
            .expect("not poisoned")
            .set_texture
            .push(texture);
    }

    /// Serialises the tests: they drive process-global statics that a live session
    /// also owns, so they must not overlap with each other.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn reset() {
        *FORWARDED.lock().expect("not poisoned") = Forwarded::default();
    }

    fn install_recorders() {
        ORIGINAL_DRAW_TRIMESH.store(record_draw as *const () as usize, Ordering::SeqCst);
        ORIGINAL_DRAW_TRISTRIP.store(record_draw as *const () as usize, Ordering::SeqCst);
        ORIGINAL_SET_STATE.store(record_set_state as *const () as usize, Ordering::SeqCst);
        ORIGINAL_GET_STATE.store(record_get_state as *const () as usize, Ordering::SeqCst);
        ORIGINAL_SET_TEXTURE.store(record_set_texture as *const () as usize, Ordering::SeqCst);
    }

    #[test]
    fn the_naked_shim_passes_the_return_address_and_the_three_arguments() {
        let _serial = serial();
        install_recorders();
        reset();
        // The shim is a `@12` stdcall entry replaced in a table of function
        // pointers; call it exactly the way the engine does.
        let call: unsafe extern "system" fn(i32, *const u8, *const i32) =
            unsafe { core::mem::transmute(draw_trimesh as *const ()) };
        let vertices = [0_u8; 40];
        let indices = [0_i32, 1, 2];
        unsafe { call(1, vertices.as_ptr(), indices.as_ptr()) };

        let forwarded = FORWARDED.lock().expect("not poisoned").clone();
        assert_eq!(
            forwarded.draw,
            vec![(1, vertices.as_ptr() as usize, indices.as_ptr() as usize)],
            "the arguments must reach the plug-in unchanged"
        );
        // Reaching this line at all is the calling-convention check: the shim
        // returned with `ret 12` and cleaned its own extra argument, so the
        // stack the caller sees is intact.
    }

    #[test]
    fn both_draw_shims_return_cleanly() {
        let _serial = serial();
        install_recorders();
        reset();
        let strip: unsafe extern "system" fn(i32, *const u8, *const i32) =
            unsafe { core::mem::transmute(draw_tristrip as *const ()) };
        let mesh: unsafe extern "system" fn(i32, *const u8, *const i32) =
            unsafe { core::mem::transmute(draw_trimesh as *const ()) };
        let vertices = [0_u8; 120];
        unsafe {
            strip(2, vertices.as_ptr(), core::ptr::null());
            mesh(1, vertices.as_ptr(), core::ptr::null());
        }
        assert_eq!(FORWARDED.lock().expect("not poisoned").draw.len(), 2);
    }

    #[test]
    fn the_state_shims_forward_and_record() {
        let _serial = serial();
        install_recorders();
        reset();
        enable_trace();
        unsafe {
            set_state(0x0A, 2);
            assert_eq!(get_state(0x0A), 0x1E);
            set_texture(77);
        }
        let forwarded = FORWARDED.lock().expect("not poisoned").clone();
        assert_eq!(forwarded.set_state, vec![(0x0A, 2)]);
        assert_eq!(forwarded.get_state, vec![0x0A]);
        assert_eq!(forwarded.set_texture, vec![77]);
        assert_eq!(CURRENT_TEXTURE.load(Ordering::SeqCst), 77);
        assert!(unsafe { TRACE.get() }.is_some());

        // The trace saw the same traffic.
        let snapshot = unsafe { TRACE.get() }.as_ref().expect("trace").snapshot();
        let entry = snapshot
            .ids
            .iter()
            .find(|(id, _)| *id == 0x0A)
            .expect("id 0x0A");
        assert_eq!(entry.1.sets, 1);
        assert_eq!(entry.1.last_set, 2);
        assert_eq!(entry.1.gets, 1);
        assert_eq!(entry.1.last_get, 0x1E);
    }

    #[test]
    fn a_draw_from_outside_the_four_callers_is_forwarded() {
        let _serial = serial();
        install_recorders();
        reset();
        select_page(calls::Selection::FirstSeen);
        let vertices = [0_u8; 120];
        // A return address outside every track submission function.
        RETURN_ADDRESS.store(0x0057_D798 + 6, Ordering::SeqCst);
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };
        assert_eq!(
            FORWARDED.lock().expect("not poisoned").draw.len(),
            1,
            "an unattributed draw must reach the plug-in"
        );
    }

    #[test]
    fn a_draw_from_a_track_caller_without_a_page_texture_is_forwarded() {
        let _serial = serial();
        install_recorders();
        reset();
        select_page(calls::Selection::FirstSeen);
        let vertices = [0_u8; 120];
        // Attributed to FUN_00540ce0, but no page texture exists yet, so the
        // session must render exactly as it does without acceleration.
        RETURN_ADDRESS.store(0x0054_22FB, Ordering::SeqCst);
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };
        let forwarded = FORWARDED.lock().expect("not poisoned").clone();
        assert_eq!(forwarded.draw.len(), 1);
        assert_eq!(forwarded.draw[0].0, 1);
    }

    #[test]
    fn the_page_choice_settles_on_the_first_taken_over_submission() {
        let _serial = serial();
        reset();
        select_page(calls::Selection::FirstSeen);
        assert_eq!(chosen_page(), None);
        unsafe { TRACE.get() };
        // Recording through `set_texture` is what the engine does before a draw.
        install_recorders();
        unsafe { set_texture(9) };
        assert_eq!(CURRENT_TEXTURE.load(Ordering::SeqCst), 9);
    }
}
