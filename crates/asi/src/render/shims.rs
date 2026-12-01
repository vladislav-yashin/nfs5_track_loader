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
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::log;
use crate::patch;
use crate::render::batch::{Batcher, Bucket, Key};
use crate::render::calls::{self, Topology};
use crate::render::d3d11::{self, Com};
use crate::render::frame::{self, Clip, Frame};
use crate::render::page::{Class, PageTable};
use crate::render::pipeline::{Draw, Pipeline};
use crate::render::trace::{self, MaterialTrace};
use crate::render::vertex::{self, Settings};
use crate::render::{capture, slots};

/// The plug-in's own entries, kept as raw addresses for the process lifetime.
static ORIGINAL_SET_STATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_STATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_TRIMESH: AtomicUsize = AtomicUsize::new(0);
/// The entries the counting gates forward to.
static ORIGINAL_DRAW_TRI: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_TRI_FAN: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_QUAD_MESH: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_SPRITE_MESH: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_QUAD: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_LINE_MESH: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DRAW_TRISTRIP: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_VIDEO_MODE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_WINDOW: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CLIP: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_TALLOC: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_TUPDATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_TFREE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_PAGE_FLIP: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CLEAR_WINDOW: AtomicUsize = AtomicUsize::new(0);

/// Set once the table rewriting has been attempted, so it happens only once.
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// How many dispatch entries were actually replaced.
static REPLACED: AtomicU32 = AtomicU32::new(0);
/// The texture the engine selected last, as the plug-in was given it: through
/// `settexture@4` or through `setstate(1, handle)`, whichever bound it.
static CURRENT_TEXTURE: AtomicU32 = AtomicU32::new(0);
/// The smallest value the plug-in accepts as a texture handle.
///
/// `THRASH_settexture` and `Driver::SetState` case 1 both end in
/// `Driver::SetTexture`, which reads a value below 16 as a selector naming the
/// stage to unbind (0 every stage, 1 stage 0, 2 stage 1) and requires
/// `handle >= 0x10000` on top of membership in the driver's own handle map
/// before it binds anything. Provenance: nfs5_enhanced, the owner's repository
/// (https://github.com/iArtorias/nfs5_enhanced), `drivers/dx11/src/driver.cpp`
/// (`IsTextureHandle`, `SetTexture`, `SetState`), commit `a6a89826`, retrieved
/// 2026-12-01.
const MIN_TEXTURE_HANDLE: u32 = 0x1_0000;
/// How many distinct values each texture-identity probe keeps per window.
const SAMPLE_SLOTS: usize = 8;
/// The values `settexture@4` was called with, and how often.
static SETTEXTURE_VALUES: [AtomicU32; SAMPLE_SLOTS] = [const { AtomicU32::new(0) }; SAMPLE_SLOTS];
static SETTEXTURE_COUNTS: [AtomicU32; SAMPLE_SLOTS] = [const { AtomicU32::new(0) }; SAMPLE_SLOTS];
static SETTEXTURE_NEXT: AtomicUsize = AtomicUsize::new(0);
/// The values `setstate` was given with id 1, which is the plug-in's other
/// texture-binding entry, and how often.
static STATE1_VALUES: [AtomicU32; SAMPLE_SLOTS] = [const { AtomicU32::new(0) }; SAMPLE_SLOTS];
static STATE1_COUNTS: [AtomicU32; SAMPLE_SLOTS] = [const { AtomicU32::new(0) }; SAMPLE_SLOTS];
static STATE1_NEXT: AtomicUsize = AtomicUsize::new(0);
/// The last handles `talloc@20` returned: the other side of the identity
/// question, printed next to the two value probes.
const HANDLE_SLOTS: usize = 8;
static HANDLE_RING: [AtomicU32; HANDLE_SLOTS] = [const { AtomicU32::new(0) }; HANDLE_SLOTS];
static HANDLE_RING_NEXT: AtomicUsize = AtomicUsize::new(0);
/// The value `[esp+0x10]` held on entry to the draw shims: the caller of the
/// forwarder at `FUN_0057D780`, when the submission came through it.
static CALLER_FRAME: AtomicUsize = AtomicUsize::new(0);
/// Invocations of the two absorbing draw entries.
static CALL_MESH: AtomicU32 = AtomicU32::new(0);
static CALL_STRIP: AtomicU32 = AtomicU32::new(0);
/// Invocations of the counting gates on the other draw-family entries.
static CALL_TRI: AtomicU32 = AtomicU32::new(0);
static CALL_TRI_FAN: AtomicU32 = AtomicU32::new(0);
static CALL_QUAD_MESH: AtomicU32 = AtomicU32::new(0);
static CALL_SPRITE_MESH: AtomicU32 = AtomicU32::new(0);
static CALL_QUAD: AtomicU32 = AtomicU32::new(0);
static CALL_LINE_MESH: AtomicU32 = AtomicU32::new(0);
/// How many draw-family calls were seen, and what became of them.
static DRAW_TOTAL: AtomicU64 = AtomicU64::new(0);
static DRAW_ATTRIBUTED: AtomicU64 = AtomicU64::new(0);
static DRAW_KNOWN_PAGE: AtomicU64 = AtomicU64::new(0);
static DRAW_ABSORBED: AtomicU64 = AtomicU64::new(0);
static DRAW_FORWARDED: AtomicU64 = AtomicU64::new(0);
/// The return addresses that matched no caller, and how often, so a session that
/// absorbs nothing says where its geometry came from.
const MISS_SLOTS: usize = 8;
static MISS_ADDRESS: [AtomicUsize; MISS_SLOTS] = [const { AtomicUsize::new(0) }; MISS_SLOTS];
static MISS_COUNT: [AtomicU32; MISS_SLOTS] = [const { AtomicU32::new(0) }; MISS_SLOTS];
/// Where the next new miss goes: the table evicts round-robin, so a front-end
/// warm-up cannot crowd out the addresses a race produces afterwards.
static MISS_NEXT: AtomicUsize = AtomicUsize::new(0);
/// When a draw-family call last arrived, so a session boundary is visible here.
static DRAWS_AT: AtomicU64 = AtomicU64::new(0);

/// The caller's return address, stored by the naked shims before the tail jump.
///
/// The engine calls the renderer from one thread, so the value is read by the
/// handler the same call jumped to, before another draw can overwrite it.
static RETURN_ADDRESS: AtomicUsize = AtomicUsize::new(0);
/// Our pipeline, leaked into a stable address once it exists.
static PIPELINE: AtomicUsize = AtomicUsize::new(0);
/// Set when the pipeline could not be created, so it is attempted once.
static PIPELINE_FAILED: AtomicBool = AtomicBool::new(false);
/// The page this milestone takes over.
static PAGE: Shared<Option<calls::PageChoice>> = Shared::new(None);
/// The logical frame the engine draws, from its own `window`/`setvideomode`/`clip`.
static FRAME: Shared<Frame> = Shared::new(Frame::EMPTY);
/// The texture pages the engine allocated and uploaded.
static PAGES: Shared<Option<PageTable>> = Shared::new(None);
/// Our own texture and view per page handle, built from the uploaded pixels.
static TEXTURES: Shared<Option<HashMap<u32, PageTexture>>> = Shared::new(None);
/// The buckets of the frame being assembled.
static BATCHER: Shared<Option<Batcher>> = Shared::new(None);
/// The material trace, when the configuration asked for one.
static TRACE: Shared<Option<MaterialTrace>> = Shared::new(None);
/// Name of the trace summary next to the executable.
pub const TRACE_FILE: &str = "nfs5_custom_tracks.material.log";
/// How many recorded calls pass between two flushes of the summary.
const TRACE_CALL_INTERVAL: u64 = 4096;
/// How long the summary may lag behind the traffic before it is written anyway.
const TRACE_FLUSH_INTERVAL: Duration = Duration::from_millis(1000);
/// How long a gap in the traffic separates two race sessions.
const TRACE_SESSION_GAP: Duration = Duration::from_secs(8);
/// Which argument of the upload was last reported as holding the pixels.
static UPLOAD_ARGUMENT_CHOICE: AtomicU32 = AtomicU32::new(0);
/// Set once a submission naming an unreadable span has been reported.
static UNREADABLE_SUBMISSION_REPORTED: AtomicBool = AtomicBool::new(false);
/// Set once an upload with no readable argument has been reported.
static UPLOAD_UNREADABLE_REPORTED: AtomicBool = AtomicBool::new(false);
/// The upload.s pixel buffer was its second argument.
const SECOND_ARGUMENT: u32 = 1;
/// The upload.s pixel buffer was its third argument.
const THIRD_ARGUMENT: u32 = 2;
/// Set once a failed write has been reported.
static TRACE_WRITE_FAILED: AtomicBool = AtomicBool::new(false);
/// Set once the taken-over page has been logged.
static PAGE_REPORTED: AtomicBool = AtomicBool::new(false);
/// Set once the first absorbed submission has been logged.
static FIRST_ABSORB_REPORTED: AtomicBool = AtomicBool::new(false);
/// The clock the flushes are measured against.
static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
/// When the summary was last written, in milliseconds since `STARTED`.
static TRACE_WRITTEN_AT: AtomicU64 = AtomicU64::new(0);
/// When a trace call was last recorded, in milliseconds since `STARTED`.
static TRACE_CALLED_AT: AtomicU64 = AtomicU64::new(0);
/// When the frame statistics were last logged.
static STATS_LOGGED_AT: AtomicU64 = AtomicU64::new(0);
/// Set when a second `THRASH_opendll` or a video-mode change invalidated the
/// device objects, so the next draw rebuilds them.
static STALE: AtomicBool = AtomicBool::new(true);

type SetStateFn = unsafe extern "system" fn(u32, u32);
type GetStateFn = unsafe extern "system" fn(u32) -> u32;
type SetTextureFn = unsafe extern "system" fn(u32);
type DrawFn = unsafe extern "system" fn(i32, *const u8, *const i32);
type SetVideoModeFn = unsafe extern "system" fn(i32, i32, i32) -> i32;
type WindowFn = unsafe extern "system" fn(u32) -> i32;
type ClipFn = unsafe extern "system" fn(i32, i32, i32, i32) -> i32;
type TallocFn = unsafe extern "system" fn(i32, i32, i32, i32, i32) -> u32;
type TupdateFn = unsafe extern "system" fn(u32, *const u8, u32) -> i32;
type TfreeFn = unsafe extern "system" fn(u32) -> i32;
type PageFlipFn = unsafe extern "system" fn() -> i32;
type ClearWindowFn = unsafe extern "system" fn() -> i32;

/// Our own texture for one page handle, and the view that samples it.
#[derive(Debug, Clone, Copy)]
struct PageTexture {
    texture: Com,
    view: Com,
}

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

/// Prepares the state the shims keep: the page table, our textures and the
/// batcher.
///
/// # Safety
///
/// Only the render thread may call this, and only before any of the entries below
/// is reached.
unsafe fn prepare() {
    let _ = unsafe { PAGES.get() }.get_or_insert_with(PageTable::new);
    let _ = unsafe { TEXTURES.get() }.get_or_insert_with(HashMap::new);
    let _ = unsafe { BATCHER.get() }.get_or_insert_with(new_batcher);
}

/// Why one dispatch entry is not replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    /// The address is outside the table the guard covers.
    OutsideTheTable,
    /// The entry holds nothing.
    Empty,
    /// The entry holds neither the plug-in's export nor a pointer inside a
    /// loaded module.
    NotTheExport { found: u32, expected: Option<u32> },
}

impl Refusal {
    /// One log clause, naming the entry that caused it.
    fn reason(self) -> String {
        match self {
            Self::OutsideTheTable => "it is outside the dispatch table".to_owned(),
            Self::Empty => "it is empty in the dispatch table".to_owned(),
            Self::NotTheExport { found, expected } => {
                let expected = expected.map_or_else(
                    || "no such export".to_owned(),
                    |value| format!("{value:#010X}"),
                );
                format!(
                    "it holds {found:#010X} where the plug-in exports {expected}, and that address \
                     is inside no loaded module"
                )
            }
        }
    }
}

/// Whether one table entry may be replaced.
///
/// The entry has to be inside the table, non-empty, and hold either the export
/// the plug-in currently resolves for that name or a pointer inside some loaded
/// module. The first condition is what makes a second install safe:
/// `THRASH_opendll` refills the table with the raw exports of the module it just
/// loaded, so a stale comparison against a previous load would rewrite an entry
/// that no longer means what we think it means. The second condition is what
/// makes a middleware installation work: a wrapper on the same call is a pointer
/// into another loaded module, it is stored as the entry's `ORIGINAL_*`, and
/// every forwarded call then goes through it instead of around it.
///
/// `in_module` answers whether an address lies inside a loaded module.
fn may_replace(
    address: usize,
    current: u32,
    expected: Option<u32>,
    in_module: bool,
) -> Result<(), Refusal> {
    if !(slots::BASE..=slots::END).contains(&address) {
        return Err(Refusal::OutsideTheTable);
    }
    if current == 0 {
        return Err(Refusal::Empty);
    }
    if expected == Some(current) || in_module {
        return Ok(());
    }
    Err(Refusal::NotTheExport {
        found: current,
        expected,
    })
}

/// An address inside this build, used to name the module that holds the shims.
fn own_anchor() {}

/// `true` when `address` lies inside this build's own image.
///
/// A second `shims::install` without an intervening refill - or a gate loop run
/// twice - finds the table still holding this build's thunk. Recording that as
/// the entry's original would make every forwarded call re-enter the shim, so
/// such an entry is refused instead of wrapped.
fn is_ours(address: usize) -> bool {
    if address == 0 {
        return false;
    }
    let ours = unsafe { crate::iat::module_of(own_anchor as *const () as usize) };
    let Some(ours) = ours else {
        return false;
    };
    let candidate = unsafe { crate::iat::module_of(address) };
    candidate == Some(ours)
}

/// Replaces the entries this build draws through, reading each current value
/// first.
///
/// `resolve` returns the address the plug-in that is loaded *now* exports for a
/// name, so every entry is checked against the current load. The write is
/// repeatable for that reason: `THRASH_opendll` refilling the table with raw
/// exports is repaired by calling this again, which is what the driver does when
/// it sees the plug-in loaded a second time.
///
/// `in_module` answers whether an address lies inside a loaded module, which is
/// how an entry a middleware wrapped is accepted: the wrapper's address becomes
/// that entry's original, so forwarding goes through it.
///
/// # Safety
///
/// Must be called on the render thread, after the table verified against the
/// plug-in's exports.
pub unsafe fn install(
    resolve: impl Fn(&str) -> Option<u32>,
    in_module: impl Fn(u32) -> bool,
) -> bool {
    if !INSTALLED.swap(true, Ordering::SeqCst) {
        unsafe { prepare() };
    }
    let replacements: [(usize, usize, &AtomicUsize, &str); 13] = [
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
        (
            slots::SET_VIDEO_MODE,
            set_video_mode as *const () as usize,
            &ORIGINAL_SET_VIDEO_MODE,
            "setvideomode",
        ),
        (
            slots::WINDOW,
            window as *const () as usize,
            &ORIGINAL_WINDOW,
            "window",
        ),
        (
            slots::CLIP,
            clip as *const () as usize,
            &ORIGINAL_CLIP,
            "clip",
        ),
        (
            slots::TALLOC,
            talloc as *const () as usize,
            &ORIGINAL_TALLOC,
            "talloc",
        ),
        (
            slots::TUPDATE,
            tupdate as *const () as usize,
            &ORIGINAL_TUPDATE,
            "tupdate",
        ),
        (
            slots::TFREE,
            tfree as *const () as usize,
            &ORIGINAL_TFREE,
            "tfree",
        ),
        (
            slots::PAGE_FLIP,
            page_flip as *const () as usize,
            &ORIGINAL_PAGE_FLIP,
            "pageflip",
        ),
        (
            slots::CLEAR_WINDOW,
            clear_window as *const () as usize,
            &ORIGINAL_CLEAR_WINDOW,
            "clearwindow",
        ),
    ];

    let mut replaced = 0_u32;
    for (address, replacement, original, name) in replacements {
        let current = unsafe { patch::read_u32(address) };
        if is_ours(current as usize) {
            log::error(format!(
                "{name} at {address:#010X} already points at this build ({current:#010X}); it is \
                 left alone rather than wrapped on itself"
            ));
            continue;
        }
        let expected = slots::SLOTS
            .iter()
            .find(|slot| slot.address == address)
            .and_then(|slot| resolve(&slot.export()));
        if let Err(refusal) = may_replace(address, current, expected, in_module(current)) {
            log::error(format!(
                "{name} at {address:#010X} is not replaced: {}",
                refusal.reason()
            ));
            continue;
        }
        original.store(current as usize, Ordering::SeqCst);
        // The table is engine data in the verified image, not code.
        unsafe { patch::write_u32(address, replacement as u32) };
        replaced += 1;
        log::info(format!(
            "dispatch entry {name} at {address:#010X} now points at {replacement:#010X} \
             (plug-in entry {current:#010X})"
        ));
    }
    // The counting gates: the other draw-family entries are observed and then
    // run untouched, so a session states which of them the world geometry uses.
    // They are not part of the arm decision - a slot that does not verify is
    // simply not counted - because they change nothing about what is drawn.
    let gates: [(usize, usize, &AtomicUsize, &str); 6] = [
        (
            slots::DRAW_TRI,
            gate_drawtri as *const () as usize,
            &ORIGINAL_DRAW_TRI,
            "drawtri",
        ),
        (
            slots::DRAW_TRI_FAN,
            gate_drawtrifan as *const () as usize,
            &ORIGINAL_DRAW_TRI_FAN,
            "drawtrifan",
        ),
        (
            slots::DRAW_QUAD_MESH,
            gate_drawquadmesh as *const () as usize,
            &ORIGINAL_DRAW_QUAD_MESH,
            "drawquadmesh",
        ),
        (
            slots::DRAW_SPRITE_MESH,
            gate_drawspritemesh as *const () as usize,
            &ORIGINAL_DRAW_SPRITE_MESH,
            "drawspritemesh",
        ),
        (
            slots::DRAW_QUAD,
            gate_drawquad as *const () as usize,
            &ORIGINAL_DRAW_QUAD,
            "drawquad",
        ),
        (
            slots::DRAW_LINE_MESH,
            gate_drawlinemesh as *const () as usize,
            &ORIGINAL_DRAW_LINE_MESH,
            "drawlinemesh",
        ),
    ];
    let mut gated = 0_u32;
    for (address, replacement, original, name) in gates {
        if !(slots::BASE..=slots::END).contains(&address) {
            continue;
        }
        let current = unsafe { patch::read_u32(address) };
        if current == 0 || is_ours(current as usize) {
            continue;
        }
        original.store(current as usize, Ordering::SeqCst);
        unsafe { patch::write_u32(address, replacement as u32) };
        gated += 1;
        if log::trace_enabled() {
            log::trace(format!(
                "counting gate {name} at {address:#010X} counts calls, then forwards to \
                 {current:#010X}"
            ));
        }
    }
    if gated != 0 {
        log::info(format!(
            "draw-family diagnostics: {gated} entry(ies) of other draw entries are counted, not \
             taken over"
        ));
    }
    // Every slot was refused: nothing is shimmed, so the mode must not claim a
    // patchable table on the strength of this call alone.
    if replaced == 0 {
        log::error("acceleration is refused: no dispatch entry could be replaced");
        REPLACED.store(0, Ordering::SeqCst);
        return false;
    }
    REPLACED.store(replaced, Ordering::SeqCst);
    true
}

/// `true` when at least one dispatch entry was actually replaced.
#[must_use]
pub fn is_installed() -> bool {
    REPLACED.load(Ordering::SeqCst) != 0
}

/// How many dispatch entries the last install replaced.
#[must_use]
pub fn replaced() -> u32 {
    REPLACED.load(Ordering::SeqCst)
}

/// Turns on the material trace for this session.
pub fn enable_trace() {
    let trace = unsafe { TRACE.get() };
    if trace.is_none() {
        *trace = Some(MaterialTrace::new());
    }
}

/// Milliseconds since the accelerated path started, or zero before it did.
fn now_ms() -> u64 {
    let started = STARTED.get_or_init(Instant::now);
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Writes the material summary where the game can find it.
///
/// The game directory is the natural place - the trace belongs next to the
/// session log - but it is often read-only or inside a protected folder, so a
/// failed write falls back to the temporary directory and, if that fails too, is
/// reported once and given up. Rendering never notices either way.
///
/// # Safety
///
/// Only the render thread may call this.
pub unsafe fn write_trace() {
    let Some(trace) = unsafe { TRACE.get() }.as_ref() else {
        return;
    };
    let text = trace.render_all();
    let mut failure: Option<(std::path::PathBuf, std::io::Error)> = None;
    for directory in trace_directories() {
        let path = directory.join(TRACE_FILE);
        match trace::write_summary(&path, &text) {
            Ok(()) => {
                TRACE_WRITTEN_AT.store(now_ms(), Ordering::SeqCst);
                return;
            }
            Err(error) => failure = Some((path, error)),
        }
    }
    TRACE_WRITTEN_AT.store(now_ms(), Ordering::SeqCst);
    if let Some((path, error)) = failure
        && !TRACE_WRITE_FAILED.swap(true, Ordering::SeqCst)
    {
        log::error(format!(
            "the material trace could not be written to '{}' ({error}); the lap still renders, \
             but its summary is lost",
            path.display()
        ));
    }
}

/// The directories the summary is tried in, in order.
fn trace_directories() -> Vec<std::path::PathBuf> {
    let mut directories = Vec::with_capacity(2);
    if let Some(root) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
    {
        directories.push(root);
    }
    let temporary = std::env::temp_dir();
    if !directories.contains(&temporary) {
        directories.push(temporary);
    }
    directories
}

/// Flushes the summary when the schedule says so.
///
/// The schedule is a second of wall clock, not a call count alone: a race of a
/// few thousand material calls would otherwise keep the whole lap in memory until
/// the process ended, which is exactly the case a play-and-quit session hits.
///
/// `calls` is the traffic counter when a material call drove this, and `None` from
/// the frame boundary, where only the clock may decide: a page flip happens sixty
/// times a second, and rewriting the whole file that often would cost more than
/// the trace is worth.
unsafe fn flush_trace_if_due(calls: Option<u64>) {
    if unsafe { TRACE.get() }.is_none() {
        return;
    }
    let now = now_ms();
    let last_call = TRACE_CALLED_AT.swap(now, Ordering::SeqCst);
    // A gap in the traffic is the menu between two races.
    let idle = now.saturating_sub(last_call) >= TRACE_SESSION_GAP.as_millis() as u64;
    if idle {
        if let Some(trace) = unsafe { TRACE.get() }.as_mut() {
            trace.finish_session();
        }
        // The session that just ended owns the misses, the handles and the page it settled on.
        reset_misses();
        reset_handles();
        reset_page_choice();
    }
    let elapsed = now.saturating_sub(TRACE_WRITTEN_AT.load(Ordering::SeqCst));
    let by_calls = calls.is_some_and(|calls| calls.is_multiple_of(TRACE_CALL_INTERVAL));
    if by_calls || elapsed >= TRACE_FLUSH_INTERVAL.as_millis() as u64 {
        unsafe { write_trace() };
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
    let calls = if let Some(trace) = unsafe { TRACE.get() }.as_mut() {
        trace.set(id, value);
        trace.calls()
    } else {
        0
    };
    unsafe { flush_trace_if_due(Some(calls)) };
    // The plug-in binds a texture through `setstate(1, handle)` as well as through
    // `settexture@4`: `Driver::SetState` masks the id to its low word and case 1 is
    // `SetTexture(value)`, so `1` and `0x10001` are the same request. The engine's
    // own `settexture@4` call sites are all in the 2D and material helpers, while
    // the geometry submitters bind nothing, which is why the world's pages arrive
    // here. Provenance: nfs5_enhanced `drivers/dx11/src/driver.cpp`, commit
    // `a6a89826`, retrieved 2026-12-01.
    if (id & 0xFFFF) == 1 {
        note_texture(value);
        sample(&STATE1_VALUES, &STATE1_COUNTS, &STATE1_NEXT, value);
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
    let calls = if let Some(trace) = unsafe { TRACE.get() }.as_mut() {
        trace.get(id, value);
        trace.calls()
    } else {
        0
    };
    unsafe { flush_trace_if_due(Some(calls)) };
    value
}

/// `setvideomode@12`, observed and forwarded.
///
/// The arguments are `(mode, buffers, depth)` - a mode *index*, not a size - so
/// this call announces the mode change and [`sample_engine_frame`] reads the size
/// the engine itself stores when it applies it. Reading the arguments as a width
/// and a height is what produced `logical frame 1x2` in the second arming run.
unsafe extern "system" fn set_video_mode(mode: i32, buffers: i32, depth: i32) -> i32 {
    if log::trace_enabled() {
        log::trace(format!(
            "setvideomode(mode {mode}, buffers {buffers}, depth {depth})"
        ));
    }
    let original = ORIGINAL_SET_VIDEO_MODE.load(Ordering::SeqCst);
    let result = if original == 0 {
        0
    } else {
        let call: SetVideoModeFn = unsafe { core::mem::transmute(original) };
        unsafe { call(mode, buffers, depth) }
    };
    // A new mode replaces the device objects: the next draw rebuilds them against
    // whatever device is current then, and the frame size is sampled again.
    if MODE.swap(mode, Ordering::SeqCst) != mode {
        unsafe { invalidate() };
    }
    unsafe { sample_engine_frame() };
    result
}

/// The mode index last announced through `setvideomode@12`.
static MODE: AtomicI32 = AtomicI32::new(-1);

/// Reads the frame the engine states and acts on a change.
///
/// The size is the engine's own screen-size dwords (see [`frame`]), which it
/// writes when it applies a display mode; sampling them here and on every page
/// flip means the mapping follows a mode change even if the mode was applied on a
/// path this build does not see.
///
/// # Safety
///
/// Only the render thread may call this, in the game's own process.
unsafe fn sample_engine_frame() {
    let Some((width, height)) = (unsafe { frame::engine_size() }) else {
        return;
    };
    let frame = unsafe { FRAME.get() };
    if !Frame::accepts(width, height) {
        if log::trace_enabled() {
            log::trace(format!(
                "the engine's frame dwords hold {width}x{height}, which is not a frame; still \
                 waiting for one"
            ));
        }
        return;
    }
    if frame.observe_video_mode(width, height) {
        log::info(format!(
            "{}: absorbed vertices map through the engine's frame, not through the render target",
            frame.report()
        ));
        unsafe { invalidate() };
    }
}

/// `window@4`, observed and forwarded.
unsafe extern "system" fn window(handle: u32) -> i32 {
    unsafe { FRAME.get() }.observe_window(handle as usize);
    let original = ORIGINAL_WINDOW.load(Ordering::SeqCst);
    if original == 0 {
        return 0;
    }
    let call: WindowFn = unsafe { core::mem::transmute(original) };
    unsafe { call(handle) }
}

/// `clip@16`, observed and forwarded.
///
/// The rectangle is in logical coordinates, which is the second source for the
/// frame size and the key that tells the two views apart in a batched frame.
unsafe extern "system" fn clip(left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    // A clip change is a new pass: the recorded mirror session clips a 720x252
    // rectangle at (918, 0) inside the same frame, so geometry held from the
    // previous clip would be drawn under this pass's viewport and land in the
    // mirror. Whatever is pending belongs to the pass that is ending.
    unsafe { flush_frame("clip change") };
    unsafe { FRAME.get() }.observe_clip(Clip::new(left, top, right, bottom));
    let original = ORIGINAL_CLIP.load(Ordering::SeqCst);
    if original == 0 {
        return 0;
    }
    let call: ClipFn = unsafe { core::mem::transmute(original) };
    unsafe { call(left, top, right, bottom) }
}

/// `talloc@20`, observed and forwarded.
unsafe extern "system" fn talloc(
    width: i32,
    height: i32,
    format: i32,
    first: i32,
    second: i32,
) -> u32 {
    let original = ORIGINAL_TALLOC.load(Ordering::SeqCst);
    if original == 0 {
        return 0;
    }
    let call: TallocFn = unsafe { core::mem::transmute(original) };
    let handle = unsafe { call(width, height, format, first, second) };
    if handle != 0 {
        // The other side of the identity question: what the program hands back
        // here is what a bind has to carry.
        record_handle(handle);
    }
    if handle != 0
        && let Some(pages) = unsafe { PAGES.get() }.as_mut()
        && let Some(meta) = pages.allocate(
            handle,
            u32::try_from(width).unwrap_or(0),
            u32::try_from(height).unwrap_or(0),
            u32::try_from(format).unwrap_or(0),
        )
    {
        log::info(format!(
            "page {handle} allocated: {}x{}, format {:#04X}; {} page(s) known",
            meta.width,
            meta.height,
            meta.format,
            pages.len()
        ));
    }
    handle
}

/// `tupdate@12`, observed and forwarded.
unsafe extern "system" fn tupdate(handle: u32, first: u32, second: u32) -> i32 {
    let original = ORIGINAL_TUPDATE.load(Ordering::SeqCst);
    let result = if original == 0 {
        0
    } else {
        let call: TupdateFn = unsafe { core::mem::transmute(original) };
        unsafe { call(handle, first as *const u8, second) }
    };
    let Some(pixels) = (unsafe { pixel_argument(handle, first, second) }) else {
        return result;
    };
    let mut settled = None;
    if let Some(pages) = unsafe { PAGES.get() }.as_mut()
        && let Some(meta) = pages.get(handle).map(|page| page.meta())
    {
        let pixels = unsafe { core::slice::from_raw_parts(pixels, meta.bytes()) };
        if pages.upload(handle, pixels) {
            settled = pages.get(handle).and_then(|page| {
                page.classification()
                    .map(|class| (class, meta, page.uploads()))
            });
        }
    }
    if let Some((class, meta, uploads)) = settled {
        // The page's pixels changed, so our own copy of them is stale.
        unsafe { forget_texture(handle) };
        log::info(format!(
            "page {handle} ({}x{}) classified {} after {uploads} upload(s): the histogram \
             decides the blend state, not a material record",
            meta.width,
            meta.height,
            class.word()
        ));
    }
    result
}

/// Picks the argument of `tupdate@12` that carries the pixels, and refuses to
/// read anything that is not committed memory.
///
/// The upload's argument order has not been established from the disassembly:
/// `DIS/` is not in the local reference checkout, so the shape of the call is
/// unverified. Dereferencing the wrong argument would not corrupt a picture, it
/// would take the game down, so the argument is chosen by asking the operating
/// system whether the range is readable for the page's size. Both candidate
/// arguments are offered, the first that answers is used, and the choice is
/// logged once so a recorded session settles the question.
///
/// # Safety
///
/// Only the render thread may call this, with the arguments the engine passed.
unsafe fn pixel_argument(handle: u32, first: u32, second: u32) -> Option<*const u8> {
    let bytes = unsafe { PAGES.get() }
        .as_ref()?
        .get(handle)
        .map(|page| page.meta().bytes())?;
    if bytes == 0 {
        return None;
    }
    // The declaration is unverified, so both candidates are offered. The labels
    // follow the C signature `tupdate( handle, second, third )`.
    for (label, value) in [("second", first), ("third", second)] {
        let pointer = value as usize;
        // A small integer is a level, a stride or a format, never a buffer.
        if pointer < MINIMUM_UPLOAD_POINTER {
            continue;
        }
        if crate::iat::is_readable(pointer, bytes) {
            // Reported whenever the choice changes rather than once, so a page
            // that first failed the probe still says which argument worked.
            let choice = match label {
                "second" => SECOND_ARGUMENT,
                _ => THIRD_ARGUMENT,
            };
            if UPLOAD_ARGUMENT_CHOICE.swap(choice, Ordering::SeqCst) != choice {
                log::info(format!(
                    "page {handle}: the upload's pixel buffer is its {label} argument at \
                     {pointer:#010X} ({bytes} bytes); the argument order of tupdate@12 is \
                     recorded as an open question until the disassembly confirms it"
                ));
            }
            return Some(pointer as *const u8);
        }
    }
    if !UPLOAD_UNREADABLE_REPORTED.swap(true, Ordering::SeqCst) {
        log::warn(format!(
            "page {handle}: neither argument of the upload is a readable buffer of {bytes} \
             bytes, so the page pixels are not captured; geometry on it is forwarded"
        ));
    }
    None
}

/// Below this address, an argument is a number rather than a buffer.
const MINIMUM_UPLOAD_POINTER: usize = 0x1_0000;

/// `tfree@4`, observed and forwarded.
unsafe extern "system" fn tfree(handle: u32) -> i32 {
    if let Some(pages) = unsafe { PAGES.get() }.as_mut() {
        pages.free(handle);
    }
    unsafe { forget_texture(handle) };
    let original = ORIGINAL_TFREE.load(Ordering::SeqCst);
    if original == 0 {
        return 0;
    }
    let call: TfreeFn = unsafe { core::mem::transmute(original) };
    unsafe { call(handle) }
}

/// `pageflip@0`, observed and forwarded.
///
/// The frame boundary: whatever the batcher is still holding belongs to this
/// frame, so it is drawn now, and the counters are reported on the same clock.
unsafe extern "system" fn page_flip() -> i32 {
    // The frame the engine is drawing with, sampled every flip: a mode applied on a
    // path this build does not see still reaches the mapping.
    unsafe { sample_engine_frame() };
    unsafe { flush_frame("pageflip") };
    unsafe { flush_trace_if_due(None) };
    unsafe { report_stats() };
    let original = ORIGINAL_PAGE_FLIP.load(Ordering::SeqCst);
    if original == 0 {
        return 0;
    }
    let call: PageFlipFn = unsafe { core::mem::transmute(original) };
    unsafe { call() }
}

/// `clearwindow@0`, observed and forwarded.
///
/// The back buffer is cleared, so pending geometry belongs to the frame being
/// closed and has to be drawn before the clear.
unsafe extern "system" fn clear_window() -> i32 {
    unsafe { flush_frame("clearwindow") };
    let original = ORIGINAL_CLEAR_WINDOW.load(Ordering::SeqCst);
    if original == 0 {
        return 0;
    }
    let call: ClearWindowFn = unsafe { core::mem::transmute(original) };
    unsafe { call() }
}

/// `settexture@4`, observed and forwarded.
unsafe extern "system" fn set_texture(texture: u32) {
    note_texture(texture);
    sample(
        &SETTEXTURE_VALUES,
        &SETTEXTURE_COUNTS,
        &SETTEXTURE_NEXT,
        texture,
    );
    let original = ORIGINAL_SET_TEXTURE.load(Ordering::SeqCst);
    if original != 0 {
        let call: SetTextureFn = unsafe { core::mem::transmute(original) };
        unsafe { call(texture) };
    }
}

/// Records the texture the engine now has bound, from either entry.
///
/// A value the plug-in reads as an unbind selector clears the selection: the
/// draw that follows samples nothing this build could take over, and carrying
/// the previous handle forward would attribute a page the game no longer has
/// bound.
fn note_texture(value: u32) {
    let bound = if value >= MIN_TEXTURE_HANDLE {
        value
    } else {
        0
    };
    CURRENT_TEXTURE.store(bound, Ordering::SeqCst);
}

/// Records one observed value in a fixed-size dedup table per window.
///
/// A count of zero marks a free slot, so a recorded zero is a real observation
/// (`settexture(0)` is how the engine unbinds every stage).
fn sample(values: &[AtomicU32], counts: &[AtomicU32], next: &AtomicUsize, value: u32) {
    for index in 0..values.len() {
        if counts[index].load(Ordering::Relaxed) != 0
            && values[index].load(Ordering::Relaxed) == value
        {
            counts[index].fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    for index in 0..values.len() {
        if counts[index].load(Ordering::Relaxed) == 0 {
            values[index].store(value, Ordering::Relaxed);
            counts[index].store(1, Ordering::Relaxed);
            return;
        }
    }
    let index = next.fetch_add(1, Ordering::Relaxed) % values.len();
    values[index].store(value, Ordering::Relaxed);
    counts[index].store(1, Ordering::Relaxed);
}

/// The most frequent values of one probe, as `value x count` clauses.
fn sample_report(values: &[AtomicU32], counts: &[AtomicU32], limit: usize) -> String {
    let mut entries: Vec<(u32, u32)> = (0..values.len())
        .filter_map(|index| {
            let count = counts[index].load(Ordering::Relaxed);
            (count != 0).then_some((values[index].load(Ordering::Relaxed), count))
        })
        .collect();
    entries.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.1));
    entries
        .iter()
        .take(limit)
        .map(|(value, count)| format!("{value:#010X}x{count}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Forgets one probe's window, so the next second reports its own traffic.
fn reset_sample(values: &[AtomicU32], counts: &[AtomicU32], next: &AtomicUsize) {
    for index in 0..values.len() {
        values[index].store(0, Ordering::Relaxed);
        counts[index].store(0, Ordering::Relaxed);
    }
    next.store(0, Ordering::Relaxed);
}

/// Records a handle `talloc@20` returned, keeping the newest few.
fn record_handle(handle: u32) {
    let index = HANDLE_RING_NEXT.fetch_add(1, Ordering::Relaxed) % HANDLE_SLOTS;
    HANDLE_RING[index].store(handle, Ordering::Relaxed);
}

/// Forgets the handles of the session that just ended, so the next second reports
/// the pages this session allocated rather than the ones a previous race did.
fn reset_handles() {
    for handle in &HANDLE_RING {
        handle.store(0, Ordering::Relaxed);
    }
    HANDLE_RING_NEXT.store(0, Ordering::Relaxed);
}

/// Reopens the automatic page choice, so each session settles on its own page.
///
/// `Selection::FirstSeen` settles on the first submission it sees, and the front
/// end binds menu pages minutes before a race: a choice kept for the whole process
/// would name a menu page the race never draws. The settle line is reopened with
/// it, so the log names the page each session actually took over.
fn reset_page_choice() {
    if let Some(choice) = unsafe { PAGE.get() }.as_mut() {
        choice.reset();
    }
    PAGE_REPORTED.store(false, Ordering::SeqCst);
}

/// The handles `talloc@20` returned most recently, oldest first.
fn handle_report() -> String {
    let mut oldest = HANDLE_RING_NEXT.load(Ordering::Relaxed) % HANDLE_SLOTS;
    let mut out = Vec::with_capacity(HANDLE_SLOTS);
    for _ in 0..HANDLE_SLOTS {
        let handle = HANDLE_RING[oldest].load(Ordering::Relaxed);
        if handle != 0 {
            out.push(format!("{handle:#010X}"));
        }
        oldest = (oldest + 1) % HANDLE_SLOTS;
    }
    out.join(", ")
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
        // One argument block further up: the caller of the forwarder, when this
        // submission was asked for by `FUN_0057D780` instead of directly.
        "mov eax, dword ptr [esp + 0x10]",
        "mov dword ptr [{outer}], eax",
        "inc dword ptr [{count}]",
        "jmp {handler}",
        slot = sym RETURN_ADDRESS,
        outer = sym CALLER_FRAME,
        count = sym CALL_MESH,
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
        "mov eax, dword ptr [esp + 0x10]",
        "mov dword ptr [{outer}], eax",
        "inc dword ptr [{count}]",
        "jmp {handler}",
        slot = sym RETURN_ADDRESS,
        outer = sym CALLER_FRAME,
        count = sym CALL_STRIP,
        handler = sym strip_handler,
    );
}

/// One counting gate: counts the call with its caller, then runs the entry.
///
/// Generated for the draw entries this build does not absorb through, so a
/// session says which of them the world geometry actually uses. Nothing is
/// decoded and nothing is drawn: the tail jump leaves the arguments and the
/// return address exactly as the engine pushed them.
macro_rules! counting_gate {
    ($name:ident, $count:ident, $original:ident) => {
        #[unsafe(naked)]
        unsafe extern "system" fn $name() {
            core::arch::naked_asm!(
                "inc dword ptr [{count}]",
                "jmp dword ptr [{original}]",
                count = sym $count,
                original = sym $original,
            );
        }
    };
}

counting_gate!(gate_drawtri, CALL_TRI, ORIGINAL_DRAW_TRI);
counting_gate!(gate_drawtrifan, CALL_TRI_FAN, ORIGINAL_DRAW_TRI_FAN);
counting_gate!(gate_drawquadmesh, CALL_QUAD_MESH, ORIGINAL_DRAW_QUAD_MESH);
counting_gate!(
    gate_drawspritemesh,
    CALL_SPRITE_MESH,
    ORIGINAL_DRAW_SPRITE_MESH
);
counting_gate!(gate_drawquad, CALL_QUAD, ORIGINAL_DRAW_QUAD);
counting_gate!(gate_drawlinemesh, CALL_LINE_MESH, ORIGINAL_DRAW_LINE_MESH);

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
/// The submission is not drawn here: it joins the bucket for its page, blend
/// class and clip rectangle, and the buckets that are thereby complete are drawn
/// in submission order. That is what turns a frame of hundreds of submissions
/// into a handful of draws without reordering anything.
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
    DRAW_TOTAL.fetch_add(1, Ordering::Relaxed);
    DRAWS_AT.store(now_ms(), Ordering::SeqCst);
    let absorbed = unsafe { try_absorb(topology, return_address, count, vertices, indices) };
    if absorbed {
        DRAW_ABSORBED.fetch_add(1, Ordering::Relaxed);
    } else {
        DRAW_FORWARDED.fetch_add(1, Ordering::Relaxed);
    }
    absorbed
}

/// Decides one submission and buckets it, without counting the outcome.
///
/// # Safety
///
/// The pointers must be the ones the engine passed to the replaced entry.
unsafe fn try_absorb(
    topology: Topology,
    return_address: usize,
    count: i32,
    vertices: *const u8,
    indices: *const i32,
) -> bool {
    let outer = CALLER_FRAME.load(Ordering::Relaxed);
    let Some(caller) = calls::caller(return_address, outer) else {
        note_miss(return_address, outer);
        return false;
    };
    DRAW_ATTRIBUTED.fetch_add(1, Ordering::Relaxed);
    if vertices.is_null() || count <= 0 {
        return false;
    }
    let Some(choice) = unsafe { PAGE.get() }.as_mut() else {
        return false;
    };
    let texture = CURRENT_TEXTURE.load(Ordering::SeqCst);
    // Nothing bound is not a page: `0` is an unbind, and passing it on would let an
    // early unbind settle an automatic selection on a handle no page can have,
    // switching the takeover off for the rest of the session.
    if !choice.absorbs((texture != 0).then_some(texture)) {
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

    let Some(texture) = (unsafe { page_texture(texture) }) else {
        return false;
    };
    DRAW_KNOWN_PAGE.fetch_add(1, Ordering::Relaxed);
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
    // The engine's pointers are only trusted once the operating system says the
    // spans are readable: a wrong count or a stale staging pointer would
    // otherwise become an out-of-bounds read in the middle of the render thread.
    let vertex_span = calls::MAX_VERTICES * stride as usize;
    if !crate::iat::is_readable(vertices as usize, vertex_span)
        || (!indices.is_null()
            && !crate::iat::is_readable(indices as usize, referenced * core::mem::size_of::<i32>()))
    {
        if !UNREADABLE_SUBMISSION_REPORTED.swap(true, Ordering::SeqCst) {
            log::warn(format!(
                "{}: a submission of {count} names a span that is not readable; it is forwarded \
                 rather than read",
                caller.name
            ));
        }
        unsafe { note_forwarded(topology, count) };
        return false;
    }
    let vertex_bytes = unsafe { core::slice::from_raw_parts(vertices, vertex_span) };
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
                unsafe { note_forwarded(topology, count) };
                return false;
            }
        };

    let key = Key {
        page: texture.handle,
        class: texture.class,
        clip: current_clip(),
    };
    // One line per submission, behind the material trace switch: it is what tells
    // a recorded lap whether the engine interleaves pages within a frame, which is
    // the question the batching policy turns on.
    if unsafe { TRACE.get() }.is_some() && log::trace_enabled() {
        log::trace(format!(
            "submission page {} as {} from {}: {} triangle(s), clip [{}, {}, {}, {}]",
            key.page,
            key.class.word(),
            caller.name,
            batch.triangles(),
            key.clip[0],
            key.clip[1],
            key.clip[2],
            key.clip[3]
        ));
    }
    let Some(batcher) = unsafe { BATCHER.get() }.as_mut() else {
        return false;
    };
    let accepted = batcher.push(key, &batch);
    if accepted.stored_triangles == 0 {
        unsafe { note_forwarded(topology, count) };
        return false;
    }
    // The one line that says the takeover is taking geometry, not just installed:
    // the session log states it once, on the first absorbed submission.
    if !FIRST_ABSORB_REPORTED.swap(true, Ordering::SeqCst) {
        log::info(format!(
            "acceleration is active: the first absorbed submission ({} triangle(s) from {} on \
             page {}) is batched for this build's own pipeline",
            batch.triangles(),
            caller.name,
            key.page
        ));
    }
    if let Err(error) = unsafe { draw_buckets(pipeline, &accepted.ready) } {
        log::error(format!(
            "the accelerated draw failed ({error}); acceleration is off for this session and \
             the submission is forwarded"
        ));
        PIPELINE_FAILED.store(true, Ordering::SeqCst);
        return false;
    }
    true
}

/// Counts a submission that the plug-in draws itself.
unsafe fn note_forwarded(topology: Topology, count: i32) {
    if let Some(batcher) = unsafe { BATCHER.get() }.as_mut() {
        batcher.note_forwarded(topology.vertex_count(count) / 3);
    }
}

/// The clip rectangle in force, as four integers, or a zero rectangle.
fn current_clip() -> [i32; 4] {
    // SAFETY: only the render thread touches the frame state.
    match unsafe { FRAME.get() }.clip() {
        Some(clip) => [clip.left, clip.top, clip.right, clip.bottom],
        None => [0; 4],
    }
}

/// Draws a set of buckets, releasing the ones that can no longer be joined.
///
/// # Safety
///
/// Only the render thread may call this, with the driver's targets current.
unsafe fn draw_buckets(pipeline: &Pipeline, buckets: &[Bucket]) -> Result<(), String> {
    if buckets.is_empty() {
        return Ok(());
    }
    let Some(settings) = settings() else {
        return Err("the logical frame size is not known yet".to_owned());
    };
    let mut draws = Vec::with_capacity(buckets.len());
    for bucket in buckets {
        let Some(page) = (unsafe { page_texture(bucket.key().page) }) else {
            return Err(format!("page {} has no texture of ours", bucket.key().page));
        };
        draws.push(Draw {
            page: page.view,
            bucket,
        });
    }
    unsafe { pipeline.draw_all(&draws, &settings) }
}

/// Draws whatever the batcher is still holding.
///
/// # Safety
///
/// Only the render thread may call this, with the driver's targets current.
unsafe fn flush_pending(reason: &str) -> bool {
    let Some(batcher) = unsafe { BATCHER.get() }.as_mut() else {
        return true;
    };
    let buckets = batcher.flush();
    if buckets.is_empty() {
        return true;
    }
    let Some(pipeline) = pipeline() else {
        return true;
    };
    if let Err(error) = unsafe { draw_buckets(pipeline, &buckets) } {
        log::warn(format!(
            "{reason}: the pending {} bucket(s) could not be drawn ({error})",
            buckets.len()
        ));
        return false;
    }
    true
}

/// Ends the frame: draws the held buckets and reports the counters.
///
/// # Safety
///
/// Only the render thread may call this, with the driver's targets current.
unsafe fn flush_frame(reason: &str) {
    unsafe { flush_pending(reason) };
}

/// The pipeline, once it exists.
fn pipeline() -> Option<&'static Pipeline> {
    let pipeline = PIPELINE.load(Ordering::SeqCst);
    if pipeline == 0 {
        return None;
    }
    Some(unsafe { &*(pipeline as *const Pipeline) })
}

/// Creates the pipeline once, on the captured device, and again after the device
/// was replaced.
fn ensure_pipeline() -> bool {
    if STALE.swap(false, Ordering::SeqCst) {
        unsafe { release_pipeline() };
    }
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
    let format = capture::target_format();
    log::info(if format == d3d11::format::UNKNOWN {
        format!(
            "accelerated pipeline ready on feature level {:#06X}; the target format is the \
             plug-in's own swap chain and is not captured",
            capture::feature_level()
        )
    } else {
        format!(
            "accelerated pipeline ready on feature level {:#06X}, target format {format:#04X}",
            capture::feature_level()
        )
    });
    true
}

/// Drops the device objects, the page textures and the frame state built on a
/// device that is about to be replaced.
///
/// # Safety
///
/// Only the render thread may call this; nothing drawn afterwards may still refer
/// to the released objects.
unsafe fn release_pipeline() {
    unsafe { flush_pending("device change") };
    let pipeline = PIPELINE.swap(0, Ordering::SeqCst);
    if pipeline != 0 {
        let pipeline = unsafe { Box::from_raw(pipeline as *mut Pipeline) };
        unsafe { pipeline.release() };
        log::info("accelerated pipeline released: the device it was built on is being replaced");
    }
    PIPELINE_FAILED.store(false, Ordering::SeqCst);
    unsafe { drop_textures() };
    if let Some(pages) = unsafe { PAGES.get() }.as_mut() {
        pages.clear();
    }
    if let Some(batcher) = unsafe { BATCHER.get() }.as_mut() {
        *batcher = new_batcher();
    }
}

/// Marks the device objects stale: the next submission rebuilds them.
///
/// # Safety
///
/// Only the render thread may call this.
pub unsafe fn invalidate() {
    STALE.store(true, Ordering::SeqCst);
    // A video-mode change or a second plug-in load may also arrive before the
    // next frame, so the held geometry is drawn while it is still valid.
    unsafe { flush_pending("mode change") };
}

/// Forgets everything this process learned about the plug-in's device.
///
/// Called when the engine loads the plug-in again: the table is refilled, the
/// device is new, and the objects built on the old one are worthless.
///
/// # Safety
///
/// Only the render thread may call this, and only between frames.
pub unsafe fn reset() {
    unsafe { release_pipeline() };
    if let Some(pages) = unsafe { PAGES.get() }.as_mut() {
        pages.clear();
    }
    if let Some(batcher) = unsafe { BATCHER.get() }.as_mut() {
        *batcher = new_batcher();
    }
}

fn new_batcher() -> Batcher {
    Batcher::new(
        crate::render::batch::DEFAULT_VERTEX_CAPACITY,
        crate::render::batch::DEFAULT_INDEX_CAPACITY,
    )
}

/// The vertex stride of the submission, from the engine's second-UV state.
///
/// The state id was read per draw as a defensive choice: the material trace has
/// not yet settled which of `0x2A` and `0x29` the four submission functions
/// drive, and a wrong stride would shear every triangle. The read is therefore
/// kept behind this function, so the trace's answer changes the body of one
/// function and nothing else.
fn vertex_stride() -> Option<u32> {
    let original = ORIGINAL_GET_STATE.load(Ordering::SeqCst);
    if original == 0 {
        return None;
    }
    let call: GetStateFn = unsafe { core::mem::transmute(original) };
    // State 0x2A selects the second texture-coordinate set.
    let second_uv = unsafe { call(vertex::STATE_SECOND_UV) };
    let stride = if second_uv == 0 {
        vertex::STRIDE_ONE_UV
    } else {
        vertex::STRIDE_TWO_UV
    };
    Some(stride)
}

/// The draw settings for this session.
///
/// The mapping divides by the frame the engine stated, never by the render
/// target's size: the plug-in stretches a 640x480 frame over a 2560x1440 target,
/// and a vertex mapped through the latter would land in the top-left corner.
fn settings() -> Option<Settings> {
    let target = unsafe { FRAME.get() }.target()?;
    Some(Settings {
        target,
        // Fog needs the engine's fog state, which milestone M3 reads.
        fog: None,
    })
}

/// Our texture for one page, built from the pixels the engine uploaded.
struct PageView {
    handle: u32,
    view: Com,
    class: Class,
}

/// The class to treat a page as when its pixels have not been seen.
const UNCAPTURED_CLASS: Class = Class::Blended;

/// Our texture and view for `handle`, creating them on first use.
///
/// # Safety
///
/// Only the render thread may call this, with a captured device.
unsafe fn page_texture(handle: u32) -> Option<PageView> {
    let class = unsafe { PAGES.get() }
        .as_ref()
        .and_then(|pages| pages.get(handle))
        .and_then(|page| page.classification())
        .unwrap_or(UNCAPTURED_CLASS);
    if let Some(textures) = unsafe { TEXTURES.get() }.as_ref()
        && let Some(texture) = textures.get(&handle)
    {
        return Some(PageView {
            handle,
            view: texture.view,
            class,
        });
    }
    let (device, _) = capture::captured()?;
    let page = unsafe { PAGES.get() }.as_ref()?.get(handle)?;
    let meta = page.meta();
    let pixels = page.pixels();
    if pixels.is_empty() {
        return None;
    }
    let texture = unsafe {
        device.create_texture_2d(
            &crate::render::d3d11::Texture2DDesc {
                width: meta.width,
                height: meta.height,
                mip_levels: 1,
                array_size: 1,
                format: crate::render::d3d11::format::B8G8R8A8_UNORM,
                usage: crate::render::d3d11::USAGE_IMMUTABLE,
                bind_flags: crate::render::d3d11::BIND_SHADER_RESOURCE,
                ..crate::render::d3d11::Texture2DDesc::default()
            },
            Some(&crate::render::d3d11::SubresourceData {
                data: pixels.as_ptr().cast_mut(),
                pitch: meta.width * 4,
                slice_pitch: 0,
            }),
        )
    }?;
    let view = unsafe { device.create_shader_resource_view(texture, core::ptr::null()) }?;
    let textures = unsafe { TEXTURES.get() }.get_or_insert_with(HashMap::new);
    textures.insert(handle, PageTexture { texture, view });
    log::info(format!(
        "page {handle} now has a texture of ours ({}x{}, {})",
        meta.width,
        meta.height,
        class.word()
    ));
    Some(PageView {
        handle,
        view,
        class,
    })
}

/// Drops our texture for one page, because its pixels changed.
///
/// # Safety
///
/// Only the render thread may call this; nothing pending may still sample it.
unsafe fn forget_texture(handle: u32) {
    unsafe { flush_pending("page upload") };
    let Some(textures) = unsafe { TEXTURES.get() }.as_mut() else {
        return;
    };
    if let Some(texture) = textures.remove(&handle) {
        unsafe {
            texture.view.release();
            texture.texture.release();
        }
    }
}

/// Drops every page texture.
///
/// # Safety
///
/// Only the render thread may call this; nothing pending may still sample them.
unsafe fn drop_textures() {
    let Some(textures) = unsafe { TEXTURES.get() }.as_mut() else {
        return;
    };
    for (_, texture) in textures.drain() {
        unsafe {
            texture.view.release();
            texture.texture.release();
        }
    }
}

/// Logs the frame counters once a second, at trace level.
///
/// # Safety
///
/// Only the render thread may call this.
unsafe fn report_stats() {
    let Some(batcher) = unsafe { BATCHER.get() }.as_ref() else {
        return;
    };
    let now = now_ms();
    let last = STATS_LOGGED_AT.load(Ordering::SeqCst);
    if now.saturating_sub(last) < 1000 {
        return;
    }
    STATS_LOGGED_AT.store(now, Ordering::SeqCst);
    // A gap in the draw traffic is the menu between two races: what the previous
    // session missed, allocated and settled on says nothing about this one.
    if now.saturating_sub(DRAWS_AT.load(Ordering::SeqCst)) >= TRACE_SESSION_GAP.as_millis() as u64 {
        reset_misses();
        reset_handles();
        reset_page_choice();
    }
    if !log::trace_enabled() {
        return;
    }
    let stats = batcher.stats();
    log::trace(format!(
        "frame counters: {} bucket(s), {} draw(s), {} absorbed triangle(s), {} forwarded",
        stats.buckets, stats.draws, stats.absorbed_triangles, stats.forwarded_triangles
    ));
    // Where the geometry actually went. `total` counts every call that reached
    // one of the draw entries this build holds, `attributed` the ones whose caller
    // is one of the geometry submitters, `known_page` the ones that also matched a
    // captured texture page. A session that absorbs nothing is read from here: a
    // zero `total` means the world is drawn through an entry this build does not
    // hold, and a `total` with a low `attributed` means the caller list is short.
    log::trace(format!(
        "draw shims: total={}, attributed={}, known_page={}, absorbed={}, forwarded={}",
        DRAW_TOTAL.load(Ordering::Relaxed),
        DRAW_ATTRIBUTED.load(Ordering::Relaxed),
        DRAW_KNOWN_PAGE.load(Ordering::Relaxed),
        DRAW_ABSORBED.load(Ordering::Relaxed),
        DRAW_FORWARDED.load(Ordering::Relaxed)
    ));
    log::trace(format!(
        "draw slots: trimesh={}, tristrip={}, drawtri={}, drawtrifan={}, drawquadmesh={}, \
         drawspritemesh={}, drawquad={}, drawlinemesh={}",
        CALL_MESH.load(Ordering::Relaxed),
        CALL_STRIP.load(Ordering::Relaxed),
        CALL_TRI.load(Ordering::Relaxed),
        CALL_TRI_FAN.load(Ordering::Relaxed),
        CALL_QUAD_MESH.load(Ordering::Relaxed),
        CALL_SPRITE_MESH.load(Ordering::Relaxed),
        CALL_QUAD.load(Ordering::Relaxed),
        CALL_LINE_MESH.load(Ordering::Relaxed)
    ));
    let misses = miss_report();
    if !misses.is_empty() {
        log::trace(format!("attribution misses: {misses}"));
    }
    // The two id spaces, side by side: the values the engine binds with, from both
    // of the plug-in's texture entries, next to the handles `talloc@20` returned.
    // A session whose `known_page` stays zero is read from this line - equal
    // values mean the bind is simply late or cleared by an unbind selector, a
    // shifted or unrelated value means the engine wraps the handle before binding.
    log::trace(format!(
        "texture identity: settexture values [{}], setstate(1) values [{}], recent talloc \
         handles [{}]",
        sample_report(&SETTEXTURE_VALUES, &SETTEXTURE_COUNTS, 5),
        sample_report(&STATE1_VALUES, &STATE1_COUNTS, 5),
        handle_report()
    ));
    reset_sample(&SETTEXTURE_VALUES, &SETTEXTURE_COUNTS, &SETTEXTURE_NEXT);
    reset_sample(&STATE1_VALUES, &STATE1_COUNTS, &STATE1_NEXT);
}

/// Records a return address that matched no geometry submitter.
fn note_miss(return_address: usize, outer: usize) {
    // The forwarder's own site names the frame above it, which is the one that
    // says who asked for the draw.
    let address = if (calls::FORWARDER_START..=calls::FORWARDER_END).contains(&return_address) {
        outer
    } else {
        return_address
    };
    for index in 0..MISS_SLOTS {
        if MISS_ADDRESS[index].load(Ordering::Relaxed) == address {
            MISS_COUNT[index].fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    // Round-robin: the newest miss always has a home, so a race that starts after
    // a busy front end still appears here.
    let index = MISS_NEXT.fetch_add(1, Ordering::Relaxed) % MISS_SLOTS;
    MISS_ADDRESS[index].store(address, Ordering::Relaxed);
    MISS_COUNT[index].store(1, Ordering::Relaxed);
}

/// Forgets the attribution-miss table.
///
/// Called on a session boundary - a gap in the draw traffic, or a finished
/// material-trace session - so the addresses a session reports belong to it.
pub fn reset_misses() {
    for index in 0..MISS_SLOTS {
        MISS_ADDRESS[index].store(0, Ordering::Relaxed);
        MISS_COUNT[index].store(0, Ordering::Relaxed);
    }
    MISS_NEXT.store(0, Ordering::Relaxed);
}

/// The five most frequent attribution misses, as one log clause.
fn miss_report() -> String {
    let mut entries: Vec<(usize, u32)> = (0..MISS_SLOTS)
        .filter_map(|index| {
            let address = MISS_ADDRESS[index].load(Ordering::Relaxed);
            let count = MISS_COUNT[index].load(Ordering::Relaxed);
            (address != 0 && count != 0).then_some((address, count))
        })
        .collect();
    entries.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.1));
    entries
        .iter()
        .take(5)
        .map(|(address, count)| format!("{address:#010X}x{count}"))
        .collect::<Vec<_>>()
        .join(", ")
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
    fn every_draw_call_is_counted_even_when_nothing_is_absorbed() {
        // The defect the first fully armed session exposed: a submission that
        // nobody recognised left every counter at zero, so the log could not say
        // whether the shim ran at all.
        let _serial = serial();
        install_recorders();
        reset();
        let total = DRAW_TOTAL.load(Ordering::Relaxed);
        let forwarded = DRAW_FORWARDED.load(Ordering::Relaxed);
        let misses = miss_report();

        RETURN_ADDRESS.store(0x0040_1234, Ordering::SeqCst);
        CALLER_FRAME.store(0, Ordering::SeqCst);
        let vertices = [0_u8; 40];
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };

        assert_eq!(DRAW_TOTAL.load(Ordering::Relaxed), total + 1, "counted");
        assert_eq!(
            DRAW_FORWARDED.load(Ordering::Relaxed),
            forwarded + 1,
            "an unattributed submission is forwarded, and counted as forwarded"
        );
        assert!(
            miss_report().contains("0x00401234"),
            "the address that owned no caller is named: {} -> {}",
            misses,
            miss_report()
        );
    }

    #[test]
    fn the_miss_table_keeps_the_newest_addresses() {
        // A front-end warm-up produces its own misses; round-robin eviction means
        // the race that follows still appears in the table instead of being
        // crowded out of a fill-once list.
        let _serial = serial();
        reset_misses();
        for index in 0..16_u32 {
            note_miss(0x0040_0000 + index as usize * 0x10, 0);
        }
        let kept: Vec<usize> = (0..MISS_SLOTS)
            .map(|index| MISS_ADDRESS[index].load(Ordering::Relaxed))
            .filter(|address| *address != 0)
            .collect();
        assert_eq!(kept.len(), MISS_SLOTS, "the table is full, not stuck");
        let oldest_kept = kept.iter().copied().min().expect("entries");
        assert_eq!(
            oldest_kept,
            0x0040_0000 + 8 * 0x10,
            "the eight oldest misses were evicted"
        );
        assert!(
            kept.contains(&(0x0040_0000 + 15 * 0x10)),
            "the newest miss is present"
        );
        reset_misses();
        assert_eq!(miss_report(), "", "a reset forgets everything");
    }

    #[test]
    fn a_counting_gate_counts_and_forwards_to_the_stored_original() {
        // The gates are naked thunks with `sym` operands: a wrong symbol or a
        // clobbered register would be invisible until a live session. This calls
        // one the way the engine does and watches both effects.
        let _serial = serial();
        static GATED: AtomicU32 = AtomicU32::new(0);
        unsafe extern "system" fn recorder() {
            GATED.fetch_add(1, Ordering::SeqCst);
        }
        ORIGINAL_DRAW_TRI.store(recorder as *const () as usize, Ordering::SeqCst);
        let before = CALL_TRI.load(Ordering::SeqCst);
        GATED.store(0, Ordering::SeqCst);

        let gate: unsafe extern "system" fn() =
            unsafe { core::mem::transmute(gate_drawtri as *const ()) };
        unsafe { gate() };

        assert_eq!(CALL_TRI.load(Ordering::SeqCst), before + 1, "counted");
        assert_eq!(
            GATED.load(Ordering::SeqCst),
            1,
            "the tail jump reached the entry the gate stored"
        );
    }

    #[test]
    fn a_draw_asked_for_through_the_forwarder_is_attributed_to_its_real_caller() {
        // `FUN_0057D780` calls the table itself, so the shim sees the forwarder's
        // own site. The frame above it is the submitter, and that is what has to be
        // attributed - otherwise the whole world is forwarded unattributed.
        let _serial = serial();
        install_recorders();
        reset();
        let attributed = DRAW_ATTRIBUTED.load(Ordering::Relaxed);
        let misses = miss_report();

        RETURN_ADDRESS.store(0x0057_D79E, Ordering::SeqCst);
        CALLER_FRAME.store(0x0054_22FB, Ordering::SeqCst);
        let vertices = [0_u8; 40];
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };

        assert_eq!(
            DRAW_ATTRIBUTED.load(Ordering::Relaxed),
            attributed + 1,
            "the real caller's frame is the one that counts"
        );
        assert_eq!(
            miss_report(),
            misses,
            "an attributed submission is not an attribution miss"
        );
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
            set_texture(0x0034_0000);
        }
        let forwarded = FORWARDED.lock().expect("not poisoned").clone();
        assert_eq!(forwarded.set_state, vec![(0x0A, 2)]);
        assert_eq!(forwarded.get_state, vec![0x0A]);
        assert_eq!(forwarded.set_texture, vec![0x0034_0000]);
        assert_eq!(CURRENT_TEXTURE.load(Ordering::SeqCst), 0x0034_0000);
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
    fn a_draw_from_outside_the_six_submitters_is_forwarded() {
        let _serial = serial();
        install_recorders();
        reset();
        select_page(calls::Selection::FirstSeen);
        let vertices = [0_u8; 120];
        // A return address outside every geometry submitter, and no frame above it
        // that would be attributed instead.
        RETURN_ADDRESS.store(0x0057_D798 + 6, Ordering::SeqCst);
        CALLER_FRAME.store(0, Ordering::SeqCst);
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
    fn an_unbound_texture_does_not_settle_the_page_choice() {
        // The sequence the review named: an unbind, then the first attributed
        // submission. Passing `0` through as a page would settle the automatic
        // selection on a handle no page has and switch the takeover off for the
        // whole session.
        let _serial = serial();
        install_recorders();
        reset();
        select_page(calls::Selection::FirstSeen);
        CURRENT_TEXTURE.store(0, Ordering::SeqCst);
        let vertices = [0_u8; 120];
        RETURN_ADDRESS.store(0x0054_22FB, Ordering::SeqCst);
        CALLER_FRAME.store(0, Ordering::SeqCst);
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };
        assert_eq!(
            chosen_page(),
            None,
            "nothing bound is not a page: the choice is still open"
        );
        assert_eq!(
            FORWARDED.lock().expect("not poisoned").draw.len(),
            1,
            "and the submission went to the plug-in as before"
        );
    }

    #[test]
    fn a_bound_texture_still_settles_the_page_choice() {
        let _serial = serial();
        install_recorders();
        reset();
        select_page(calls::Selection::FirstSeen);
        CURRENT_TEXTURE.store(0x0034_2000, Ordering::SeqCst);
        let vertices = [0_u8; 120];
        RETURN_ADDRESS.store(0x0054_22FB, Ordering::SeqCst);
        CALLER_FRAME.store(0, Ordering::SeqCst);
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };
        assert_eq!(
            chosen_page(),
            Some(0x0034_2000),
            "the first attributed submission of a bound page settles it"
        );
    }

    #[test]
    fn a_front_end_page_choice_is_reopened_at_a_session_boundary() {
        // The front end binds menu pages minutes before a race. A choice kept for
        // the whole process would name a menu page the race never draws, and every
        // submission of the race would be forwarded.
        let _serial = serial();
        install_recorders();
        reset();
        select_page(calls::Selection::FirstSeen);
        let vertices = [0_u8; 120];
        RETURN_ADDRESS.store(0x0054_22FB, Ordering::SeqCst);
        CALLER_FRAME.store(0, Ordering::SeqCst);

        // The menu settles the choice on a front-end page.
        CURRENT_TEXTURE.store(0x0034_8000, Ordering::SeqCst);
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };
        assert_eq!(
            chosen_page(),
            Some(0x0034_8000),
            "the menu's page is what the process would otherwise keep"
        );

        // The session boundary the log sees - a gap in the draw traffic.
        reset_page_choice();
        assert_eq!(
            chosen_page(),
            None,
            "the new session starts with an open choice"
        );

        // The race's own page settles it again.
        CURRENT_TEXTURE.store(0x0034_9000, Ordering::SeqCst);
        unsafe { mesh_handler(1, vertices.as_ptr(), core::ptr::null()) };
        assert_eq!(
            chosen_page(),
            Some(0x0034_9000),
            "the new session settles on the page it actually binds"
        );
    }

    #[test]
    fn a_configured_page_survives_the_session_boundary() {
        // Only the automatic choice is reopened: a handle named in the
        // configuration is the owner's decision, not a guess to be discarded.
        let _serial = serial();
        select_page(calls::Selection::Handle(0x1234));
        reset_page_choice();
        assert_eq!(chosen_page(), Some(0x1234));
        assert!(
            !PAGE_REPORTED.load(Ordering::SeqCst),
            "the settle line is reopened with the choice"
        );
    }

    #[test]
    fn the_first_install_replaces_an_entry_that_holds_the_export() {
        let address = slots::SET_STATE;
        assert_eq!(
            may_replace(address, 0x1234_5678, Some(0x1234_5678), false),
            Ok(())
        );
    }

    #[test]
    fn a_second_install_replaces_a_refilled_table() {
        // `THRASH_opendll` refills the table with the raw exports of the module it
        // just loaded, which is a different address after a second load. The same
        // write has to accept it, or acceleration would die silently on a reload.
        let address = slots::DRAW_TRIMESH;
        assert_eq!(
            may_replace(address, 0x2222_0000, Some(0x2222_0000), false),
            Ok(()),
            "the refilled entry is the new module.s export"
        );
    }

    #[test]
    fn an_entry_a_middleware_wrapped_is_accepted_and_forwarded_through() {
        // The owner's session: `pageflip@0` holds a thunk in
        // `nfs5_enhanced.asi`, not the plug-in's export. Replacing it is allowed
        // because the thunk lives in a loaded module, and `install` stores the
        // thunk as the entry's original, so the wrapper stays in the chain.
        let address = slots::PAGE_FLIP;
        let wrapper = 0x720E_D5D5;
        let export = 0x736B_CC73;
        assert_eq!(
            may_replace(address, wrapper, Some(export), true),
            Ok(()),
            "a wrapper in a loaded module is forwarded through, not refused"
        );
        // The same value with nothing behind it is still refused: there would be
        // nothing to forward to.
        assert_eq!(
            may_replace(address, wrapper, Some(export), false),
            Err(Refusal::NotTheExport {
                found: wrapper,
                expected: Some(export),
            })
        );
        assert!(
            Refusal::NotTheExport {
                found: wrapper,
                expected: Some(export),
            }
            .reason()
            .contains("inside no loaded module"),
            "the refusal names why a pointer is not acceptable"
        );
    }

    #[test]
    fn an_entry_that_is_not_the_loaded_export_is_refused() {
        let address = slots::DRAW_TRISTRIP;
        // The table still holds the previous module.s export.
        assert_eq!(
            may_replace(address, 0x1111_0000, Some(0x2222_0000), false),
            Err(Refusal::NotTheExport {
                found: 0x1111_0000,
                expected: Some(0x2222_0000),
            })
        );
        // The plug-in does not resolve the name at all.
        assert!(matches!(
            may_replace(address, 0x1111_0000, None, false),
            Err(Refusal::NotTheExport { .. })
        ));
        // An empty entry, and one outside the table the guard covers.
        assert_eq!(
            may_replace(address, 0, Some(0x2222_0000), true),
            Err(Refusal::Empty)
        );
        assert_eq!(
            may_replace(0x006B_D900, 0x2222_0000, Some(0x2222_0000), true),
            Err(Refusal::OutsideTheTable)
        );
        assert!(
            Refusal::NotTheExport {
                found: 1,
                expected: None,
            }
            .reason()
            .contains("no such export")
        );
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
        unsafe { set_texture(0x0034_1000) };
        assert_eq!(CURRENT_TEXTURE.load(Ordering::SeqCst), 0x0034_1000);
    }

    #[test]
    fn a_state_write_of_id_one_binds_the_texture_too() {
        // The session that absorbed nothing: the geometry submitters never call
        // `settexture@4` (all 17 of its call sites are 2D and material helpers),
        // so the world's page has to arrive through `setstate(1, handle)`, which
        // `Driver::SetState` hands to `SetTexture`.
        let _serial = serial();
        install_recorders();
        reset();
        reset_sample(&SETTEXTURE_VALUES, &SETTEXTURE_COUNTS, &SETTEXTURE_NEXT);
        reset_sample(&STATE1_VALUES, &STATE1_COUNTS, &STATE1_NEXT);

        unsafe { set_state(1, 0x0034_2000) };
        assert_eq!(
            CURRENT_TEXTURE.load(Ordering::SeqCst),
            0x0034_2000,
            "id 1 binds the handle the engine passed"
        );
        unsafe { set_state(0x1_0001, 0x0034_3000) };
        assert_eq!(
            CURRENT_TEXTURE.load(Ordering::SeqCst),
            0x0034_3000,
            "the plug-in masks the id to its low word, so 0x10001 is the same state"
        );
        unsafe { set_state(1, 2) };
        assert_eq!(
            CURRENT_TEXTURE.load(Ordering::SeqCst),
            0,
            "a value below 0x10000 is an unbind selector, not a handle"
        );
        unsafe { set_state(0x0A, 0x0034_4000) };
        assert_eq!(
            CURRENT_TEXTURE.load(Ordering::SeqCst),
            0,
            "another state does not touch the bound texture"
        );
        unsafe { set_texture(0x0034_5000) };
        assert_eq!(
            CURRENT_TEXTURE.load(Ordering::SeqCst),
            0x0034_5000,
            "both entries write the same selection"
        );
        unsafe { set_texture(0) };
        assert_eq!(
            CURRENT_TEXTURE.load(Ordering::SeqCst),
            0,
            "unbinding every stage clears it"
        );

        // The arguments still reach the plug-in untouched, and the probe kept the
        // values from each path so a recorded session can compare them by name.
        let forwarded = FORWARDED.lock().expect("not poisoned").clone();
        assert_eq!(
            forwarded.set_state,
            vec![
                (1, 0x0034_2000),
                (0x1_0001, 0x0034_3000),
                (1, 2),
                (0x0A, 0x0034_4000)
            ]
        );
        assert!(sample_report(&STATE1_VALUES, &STATE1_COUNTS, 5).contains("0x00342000"));
        assert!(sample_report(&SETTEXTURE_VALUES, &SETTEXTURE_COUNTS, 5).contains("0x00345000"));
        reset_sample(&SETTEXTURE_VALUES, &SETTEXTURE_COUNTS, &SETTEXTURE_NEXT);
        reset_sample(&STATE1_VALUES, &STATE1_COUNTS, &STATE1_NEXT);
    }
}
