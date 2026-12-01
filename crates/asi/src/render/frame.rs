//! The logical frame the engine draws, and the view it draws with.
//!
//! The render target is much larger than the frame the engine thinks it owns: a
//! recorded session runs `setvideomode(640, 480, ...)` and renders through a
//! 2560x1440 swap chain, the plug-in stretching the logical frame over the whole
//! target through the viewport. Screen-space vertices are expressed in the
//! *logical* frame, so the mapping to clip space divides by 640 and 480 - never
//! by the swap chain's size. Dividing by the back buffer would put every vertex
//! in the top-left quarter of the picture.
//!
//! Three engine calls describe that frame, and all three are observed:
//!
//! - `setvideomode@12(width, height, bpp)` states the logical size outright, and
//!   is the only source the mapping trusts;
//! - `clip@16(x0, y0, x1, y1)` states a rectangle in the same logical space, so a
//!   rectangle that reaches past the known frame proves the frame is at least
//!   that large ([`Frame::observe_clip`]);
//! - `window@4(hwnd)` names the window the frame is presented in, which the log
//!   reports and which a video-mode change is detected against.
//!
//! Until one of the first two has been seen the frame size is unknown, and the
//! accelerated path forwards instead of guessing: an unknown frame is a bug in
//! the interception, not a size to assume.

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

    /// Records `setvideomode@12`.
    ///
    /// A change of size bumps [`Frame::revision`], which is what makes the
    /// accelerated path drop the objects it built for the previous device.
    /// Returns whether the size differs from the one already known.
    pub fn observe_video_mode(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        let changed = self.video_mode != Some((width, height));
        self.video_mode = Some((width, height));
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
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
