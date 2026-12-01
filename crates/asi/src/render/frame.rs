//! The logical frame the engine draws, and the view it draws with.
//!
//! The render target is much larger than the frame the engine thinks it owns: a
//! recorded session runs in a 640x480 logical frame and renders through a
//! 2560x1440 swap chain, the plug-in stretching the logical frame over the whole
//! target through the viewport. Screen-space vertices are expressed in the
//! *logical* frame, so the mapping to clip space divides by 640 and 480 - never
//! by the swap chain's size. Dividing by the back buffer would put every vertex
//! in the top-left quarter of the picture.
//!
//! Where the frame comes from was corrected after the second arming run. It is
//! **not** `setvideomode@12`'s arguments: the plug-in's own signature is
//! `_THRASH_setvideomode@12(mode, buffers, depth)`, a mode *index* and a depth,
//! and the game calls it as `setvideomode(mode, 2, 2)` from `0x00538B30`. The log
//! line `logical frame 1x2` was that call being read as a width and a height.
//!
//! The frame itself is what the engine stores when it applies a mode: the game
//! function at `0x0044E2C0` writes the mode record's width to `0x00619784`, its
//! height to `0x00619788` and its depth to `0x0061978C`, and its default path
//! writes `0x280` and `0x1E0` - 640 and 480. Those two dwords are therefore the
//! logical frame, they exist before the first mode change (the default), and
//! [`engine_size`] samples them.
//!
//! Three engine calls are still observed, for the reasons below:
//!
//! - `setvideomode@12(mode, buffers, depth)` is where a mode change is announced,
//!   so the accelerated path drops what it built for the previous mode;
//! - `clip@16(x0, y0, x1, y1)` states a rectangle in the same logical space, kept
//!   as the key that tells the passes of one frame apart;
//! - `window@4(hwnd)` names the window the frame is presented in, which the log
//!   reports.
//!
//! Until the frame dwords hold a size the engine could have stated, the frame size
//! is unknown and the accelerated path forwards instead of guessing: an unknown
//! frame is a bug in the interception, not a size to assume.

// The report and the clip arithmetic are the contract this module documents; the
// loader itself only needs the target and the revision.
#![cfg_attr(not(test), allow(dead_code))]

use crate::render::vertex::Target;

/// A rectangle in logical screen coordinates, as `clip@16` states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clip {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Clip {
    /// The rectangle `clip@16` was called with.
    #[must_use]
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Width in logical pixels, never negative.
    #[must_use]
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    /// Height in logical pixels, never negative.
    #[must_use]
    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    /// `true` when the rectangle covers no pixels.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }
}

/// The smallest logical frame the engine is believed to state.
///
/// The engine writes its screen size in one place, from the mode record it is
/// applying, and its default is 640x480. A value outside the range the game can
/// actually offer - below the smallest mode (320x200) or above any display
/// (16384) - means the interception is reading the wrong thing, so it is refused
/// and the mapping keeps waiting rather than dividing by it.
pub const MIN_WIDTH: u32 = 320;
/// See [`MIN_WIDTH`].
pub const MIN_HEIGHT: u32 = 200;

/// The engine's own screen width, written when a display mode is applied.
///
/// `0x0044E2C0` stores the mode record's width here, and its default path stores
/// `0x280` (640).
pub const WIDTH_ADDRESS: usize = 0x0061_9784;
/// The engine's own screen height; the same function stores `0x1E0` (480) by
/// default.
pub const HEIGHT_ADDRESS: usize = 0x0061_9788;

/// The frame the engine itself states, read from its screen-size dwords.
///
/// The values are returned as stored; [`Frame::accepts`] decides whether they can
/// be the frame.
///
/// # Safety
///
/// Only in the game's own process, after the executable guard accepted the image.
#[cfg(target_arch = "x86")]
#[must_use]
pub unsafe fn engine_size() -> Option<(u32, u32)> {
    if !crate::iat::is_readable(WIDTH_ADDRESS, 4) || !crate::iat::is_readable(HEIGHT_ADDRESS, 4) {
        return None;
    }
    let width = unsafe { crate::patch::read_u32(WIDTH_ADDRESS) };
    let height = unsafe { crate::patch::read_u32(HEIGHT_ADDRESS) };
    Some((width, height))
}

/// What the engine has told us about the frame it is drawing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Frame {
    video_mode: Option<(u32, u32)>,
    clip: Option<Clip>,
    window: usize,
    revision: u32,
}

impl Frame {
    /// A frame nothing has been observed of yet, as a constant so the shims can
    /// hold one without running code before `DllMain`.
    pub const EMPTY: Self = Self {
        video_mode: None,
        clip: None,
        window: 0,
        revision: 0,
    };

    /// A frame nothing has been observed of yet.
    #[must_use]
    pub fn new() -> Self {
        Self::EMPTY
    }

    /// Records the frame the engine states.
    ///
    /// The caller reads [`WIDTH_ADDRESS`] and [`HEIGHT_ADDRESS`]; this only decides
    /// whether the pair can be a frame. A change of size bumps [`Frame::revision`],
    /// which is what makes the accelerated path drop the objects it built for the
    /// previous frame. Returns whether the size differs from the one known.
    ///
    /// A size the engine cannot mean is refused: see [`Frame::accepts`].
    pub fn observe_video_mode(&mut self, width: u32, height: u32) -> bool {
        if !Self::accepts(width, height) {
            return false;
        }
        let changed = self.video_mode != Some((width, height));
        self.video_mode = Some((width, height));
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }

    /// Whether a stated size can be the logical frame.
    ///
    /// Rejects zero, anything below [`MIN_WIDTH`]/[`MIN_HEIGHT`], and anything
    /// larger than a display: the engine stores its screen size in one place, and a
    /// value outside the range the game can offer means the wrong thing was read.
    #[must_use]
    pub fn accepts(width: u32, height: u32) -> bool {
        (MIN_WIDTH..=16_384).contains(&width) && (MIN_HEIGHT..=16_384).contains(&height)
    }

    /// Records `window@4`.
    pub fn observe_window(&mut self, window: usize) {
        self.window = window;
    }

    /// Records `clip@16` and returns the rectangle that was stored.
    ///
    /// The rectangle is kept as the key that tells the passes of one frame
    /// apart: the rear view is a second pass of the same submission functions
    /// under a different clip, not a separate target. It is deliberately *not*
    /// used to size the frame - a recorded session clips the mirror at
    /// `[918, 0..1638, 252]` inside a 2560-wide target while the logical frame is
    /// 640 wide, so clip coordinates are not a frame size.
    pub fn observe_clip(&mut self, clip: Clip) -> Clip {
        self.clip = Some(clip);
        clip
    }

    /// The clip rectangle last stated, or `None`.
    #[must_use]
    pub fn clip(&self) -> Option<Clip> {
        self.clip
    }

    /// The logical frame size, once the engine has stated one.
    #[must_use]
    pub fn size(&self) -> Option<(u32, u32)> {
        self.video_mode
    }

    /// The target an absorbed vertex maps through, or `None` while the logical
    /// frame is unknown.
    ///
    /// This is the gate: nothing is drawn with a target that was not stated by
    /// the engine itself.
    #[must_use]
    pub fn target(&self) -> Option<Target> {
        let (width, height) = self.video_mode?;
        Target::new(width, height)
    }

    /// Counts video-mode changes, and clip rectangles that widened the frame.
    #[must_use]
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// One line naming the frame, for the session log.
    #[must_use]
    pub fn report(&self) -> String {
        match (self.video_mode, self.clip) {
            (Some((width, height)), Some(clip)) => format!(
                "logical frame {width}x{height} in window {:#010X}, clip {}x{} at ({}, {})",
                self.window,
                clip.width(),
                clip.height(),
                clip.left,
                clip.top
            ),
            (Some((width, height)), None) => format!(
                "logical frame {width}x{height} in window {:#010X}",
                self.window
            ),
            (None, _) => format!(
                "logical frame not stated yet (window {:#010X})",
                self.window
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_maps_by_the_logical_size_not_the_render_target() {
        // The recorded session: `setvideomode(640, 480)` under a 2560x1440 swap
        // chain. The centre of the logical frame is the centre of the picture.
        let mut frame = Frame::new();
        frame.observe_video_mode(640, 480);
        let target = frame.target().expect("the frame is stated");
        assert_eq!(target, Target::new(640, 480).expect("640x480"));
        let centre = target.clip(319.5, 239.5, 0.5);
        assert!(
            (centre[0] - 0.0).abs() < 1e-3,
            "centre of the logical frame maps to the centre of the target, got {}",
            centre[0]
        );
        assert!((centre[1] - 0.0).abs() < 1e-3, "and vertically");
        // The right edge of the logical frame is the right edge of the picture;
        // dividing by the 2560-wide back buffer would land at -0.5 instead.
        let edge = target.clip(639.5, 0.0, 0.0);
        assert!((edge[0] - 1.0).abs() < 1e-3, "right edge, got {}", edge[0]);
    }

    #[test]
    fn a_frame_is_unknown_until_the_engine_states_one() {
        let mut frame = Frame::new();
        assert!(frame.target().is_none());
        assert!(frame.size().is_none());
        assert!(frame.report().contains("not stated"));
        frame.observe_window(0x0012_3456);
        assert!(
            frame.target().is_none(),
            "a window handle is not a frame size"
        );
    }

    #[test]
    fn a_size_the_engine_cannot_state_is_not_a_frame() {
        // The second arming run logged `logical frame 1x2`: that was
        // `setvideomode(mode 1, buffers 2, depth 2)` from `0x00538B30` being read as
        // a size. Whatever a misread produces must not become the divisor.
        let mut frame = Frame::new();
        assert!(!Frame::accepts(1, 2));
        assert!(!frame.observe_video_mode(1, 2));
        assert!(
            frame.target().is_none(),
            "a misread must not become the mapping's divisor"
        );
        assert!(frame.report().contains("not stated"));
        // The engine's own default, which `0x0044E2C0` stores before any mode
        // change, is accepted.
        assert!(Frame::accepts(640, 480));
        assert!(frame.observe_video_mode(640, 480));
        assert_eq!(frame.size(), Some((640, 480)));
        assert_eq!(frame.target(), Target::new(640, 480));
    }

    #[test]
    fn the_smallest_accepted_frame_is_the_lowest_video_mode() {
        assert_eq!((MIN_WIDTH, MIN_HEIGHT), (320, 200));
        let mut frame = Frame::new();
        assert!(frame.observe_video_mode(MIN_WIDTH, MIN_HEIGHT));
        assert!(!frame.observe_video_mode(MIN_WIDTH - 1, MIN_HEIGHT));
        assert!(!frame.observe_video_mode(MIN_WIDTH, MIN_HEIGHT - 1));
        // Absurd sizes are refused too, and never replace a stated frame.
        assert!(!frame.observe_video_mode(20_000, 480));
        assert_eq!(frame.size(), Some((MIN_WIDTH, MIN_HEIGHT)));
    }

    #[test]
    fn a_degenerate_video_mode_is_ignored() {
        let mut frame = Frame::new();
        assert!(!frame.observe_video_mode(0, 480));
        assert!(!frame.observe_video_mode(640, 0));
        assert!(frame.size().is_none());
        let revision = frame.revision();
        assert_eq!(revision, 0, "a refused mode is not a change");
    }

    #[test]
    fn a_video_mode_change_bumps_the_revision_once() {
        let mut frame = Frame::new();
        assert!(frame.observe_video_mode(640, 480));
        let first = frame.revision();
        assert!(
            !frame.observe_video_mode(640, 480),
            "the same size is not a change"
        );
        assert_eq!(frame.revision(), first);
        assert!(frame.observe_video_mode(800, 600));
        assert_eq!(frame.revision(), first + 1);
        assert_eq!(frame.size(), Some((800, 600)));
    }

    #[test]
    fn a_clip_inside_the_frame_leaves_it_alone() {
        let mut frame = Frame::new();
        frame.observe_video_mode(640, 480);
        let revision = frame.revision();
        let clip = frame.observe_clip(Clip::new(0, 0, 640, 480));
        assert_eq!(clip.width(), 640);
        assert_eq!(frame.size(), Some((640, 480)));
        assert_eq!(frame.revision(), revision, "no widening, no revision");
    }

    #[test]
    fn a_clip_beyond_the_frame_does_not_resize_it() {
        let mut frame = Frame::new();
        frame.observe_video_mode(640, 480);
        let revision = frame.revision();
        // A recorded session clips the mirror at 1638 inside a 2560-wide target
        // while the logical frame stays 640 wide: the clip is a pass key, never a
        // frame size.
        assert_eq!(
            frame.observe_clip(Clip::new(918, 0, 1638, 252)),
            Clip::new(918, 0, 1638, 252)
        );
        assert_eq!(frame.size(), Some((640, 480)));
        assert_eq!(frame.revision(), revision, "a clip is not a change");
    }

    #[test]
    fn an_empty_clip_is_reported_as_empty() {
        assert!(Clip::new(10, 10, 10, 40).is_empty());
        assert!(Clip::new(10, 10, 40, 10).is_empty());
        assert!(!Clip::new(0, 0, 1, 1).is_empty());
        assert_eq!(Clip::new(918, 0, 1638, 252).width(), 720);
        assert_eq!(Clip::new(918, 0, 1638, 252).height(), 252);
    }

    #[test]
    fn the_report_names_the_frame_and_the_clip() {
        let mut frame = Frame::new();
        frame.observe_window(0x0001_0000);
        frame.observe_video_mode(640, 480);
        frame.observe_clip(Clip::new(918, 0, 1638, 252));
        let report = frame.report();
        assert!(report.contains("640x480"), "{report}");
        assert!(report.contains("720x252"), "{report}");
    }
}
