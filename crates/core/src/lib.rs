//! Shared custom-track package contract for Need for Speed: Porsche Unleashed.
//!
//! The crate owns the versioned manifest, package discovery, validation and the
//! name mapping the runtime loader uses to serve packaged resources. It has no
//! platform dependencies so the same code can be exercised headless and linked
//! into the 32-bit ASI.

#![forbid(unsafe_code)]
// A discovery finding carries its message, directory and context inline; the
// extra size is irrelevant for a startup-time check that reports at most a few
// dozen findings.
#![allow(clippy::result_large_err)]

mod catalogue;
mod diagnostic;
mod discover;
mod manifest;
mod package;
pub mod static_batch;
pub mod static_projection;
pub mod static_world;
mod stock;
pub mod track_geometry;
pub mod track_primitives;
pub mod visibility;

pub use catalogue::{
    FIRST_PACKAGE_TITLE, LABEL_SPAN, LabelIds, SELECTOR_OFFSET, encode_record,
    encode_record_with_type, missing_catalogue_records, next_free_number, next_free_title,
    plan_labels, refresh_catalogue_track_types,
};
pub use diagnostic::{Diagnostic, Severity, codes};
pub use discover::{Discovery, DiscoveryOptions, RejectedPackage, discover};
pub use manifest::{
    MAX_AUTHOR_LEN, MAX_ID_LEN, MAX_NAME_LEN, MAX_RESOURCE_NAME_LEN, MAX_VERSION_LEN, Manifest,
    ResourceKind, Resources, SCHEMA_VERSION, TrackType, is_package_resource_name,
};
pub use package::{MANIFEST_FILE, Package, load_package};
pub use stock::{RECORD_STRIDE, StockCatalogue, locate_catalogue};

/// Directory, relative to the game root, that holds installed packages.
pub const CUSTOM_TRACKS_DIR: &str = "CustomTracks";
