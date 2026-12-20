//! Accelerated custom-track rendering.
//!
//! The engine does not own a graphics device: it resolves a renderer plug-in by
//! name and calls it through a 36-entry dispatch table of function pointers. This
//! module takes over the geometry of one material page on the way to that plug-in
//! and draws it through a pipeline of its own, on the device the plug-in created.
//!
//! The layers, from the outside in:
//!
//! - [`driver`] observes the plug-in loading and the dispatch table being filled,
//!   and verifies the table against the plug-in's exports before anything is
//!   overwritten ([`slots`]).
//! - [`capture`] takes the device, immediate context and swap chain from the
//!   plug-in's own call to `D3D11CreateDeviceAndSwapChain`.
//! - [`shims`] replace the table entries the track submission path uses, forward
//!   every call that is not ours, and attribute the ones that are ([`calls`]).
//! - [`pipeline`] draws the absorbed triangles, and [`vertex`], [`shader`] and
//!   [`reference`] hold the arithmetic it is checked against.
//! - [`plan`] decides whether any of this runs, and [`trace`] records the material
//!   traffic that settles which state id carries the track blend decision.
//!
//! Nothing here replaces, renames or edits a file on disk. The plug-in stays
//! byte-identical; only its dispatch table in memory is redirected, and only for
//! the entries this milestone draws through.

#[cfg(all(windows, target_arch = "x86"))]
mod append_ab;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod append_shadow;
#[cfg(all(windows, any(target_arch = "x86", test)))]
pub mod arm;
pub mod batch;
pub mod calls;
#[cfg(all(windows, target_arch = "x86"))]
pub mod capture;
#[cfg(all(windows, any(target_arch = "x86", test)))]
pub mod d3d11;
#[cfg(all(windows, target_arch = "x86"))]
pub mod driver;
pub mod frame;
#[cfg(target_arch = "x86")]
mod group_draw_trace;
#[cfg(any(test, all(windows, target_arch = "x86")))]
mod indexed_draw;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod mapped_track;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod mesh_profile;
#[cfg(any(test, all(windows, target_arch = "x86")))]
mod native_append;
#[cfg(any(test, all(windows, target_arch = "x86")))]
mod native_reserve;
pub mod page;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod pass_trace;
#[cfg(all(windows, any(target_arch = "x86", test)))]
pub mod pipeline;
pub mod plan;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod pre_gather;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod projection_batch;
#[cfg(test)]
pub mod reference;
#[cfg(all(windows, any(target_arch = "x86", test)))]
pub mod shader;
#[cfg(all(windows, target_arch = "x86"))]
pub mod shims;
pub mod slots;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod stock_preview;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod target_trace;
pub mod trace;
#[cfg(all(windows, target_arch = "x86"))]
pub(crate) mod transform_trace;
pub mod vertex;

use core::ffi::c_void;

/// What the loader hands the accelerated path.
#[derive(Debug, Clone)]
pub struct Acceleration {
    /// `renderer.accelerate_rendering` from the configuration.
    pub enabled: bool,
    /// The renderer plug-in the accelerated path waits for.
    pub plugin: String,
    /// The page whose geometry is drawn through our own pipeline.
    pub page: calls::Selection,
    /// Whether the material trace runs for this session.
    pub trace: bool,
    /// Whether the executable guard accepted the running image.
    pub executable_verified: bool,
}

/// Installs the accelerated path's observation layer.
///
/// Nothing is drawn here: the dispatch table is rewritten only after the plug-in
/// loaded, its exports resolved and the table verified.
#[cfg(all(windows, target_arch = "x86"))]
pub fn install(module: *mut c_void, settings: &Acceleration) -> bool {
    use crate::log;

    if !settings.enabled {
        log::info(plan::Mode::Disabled("switched off in the configuration").describe());
        return false;
    }
    if !settings.executable_verified {
        log::info(
            plan::Mode::Compatibility("the executable guard did not accept this image").describe(),
        );
        return false;
    }

    shims::select_page(settings.page);
    if settings.trace {
        shims::enable_trace();
        log::info("material trace enabled: state ids and values are summarised per session");
    }

    let watched = unsafe {
        driver::install(
            module,
            &settings.plugin,
            settings.enabled,
            settings.executable_verified,
        )
    };
    // The import watch cannot see a plug-in that a middleware loads from its own
    // module, so the takeover is also armed from the engine's own renderer calls:
    // the gates verify the table against the module that owns it, by address,
    // whenever the engine reaches one of them.
    let gated = unsafe { arm::install_gates() };
    if watched {
        log::info(format!(
            "acceleration armed for '{}', page {}",
            settings.plugin,
            match settings.page {
                calls::Selection::Handle(handle) => format!("handle {handle}"),
                calls::Selection::All => "filter disabled (all captured race pages)".to_owned(),
            }
        ));
    }
    watched || gated > 0
}

/// Installs the accelerated path's observation layer.
#[cfg(not(all(windows, target_arch = "x86")))]
pub fn install(_module: *mut c_void, _settings: &Acceleration) -> bool {
    crate::log::warn(format!(
        "{}: this build has no accelerated rendering (build for i686-pc-windows-gnu)",
        plan::Mode::Compatibility("the accelerated path is not compiled into this build")
            .describe()
    ));
    false
}
