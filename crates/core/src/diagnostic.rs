use serde::Serialize;

/// Severity of a discovery finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The package stays usable, but the author should look at the finding.
    Warning,
    /// The package is excluded from the loader.
    Error,
}

/// Stable, machine-readable finding codes.
pub mod codes {
    pub const MANIFEST_MISSING: &str = "manifest_missing";
    pub const MANIFEST_UNREADABLE: &str = "manifest_unreadable";
    pub const MANIFEST_INVALID_JSON: &str = "manifest_invalid_json";
    pub const UNSUPPORTED_SCHEMA: &str = "unsupported_schema";
    pub const INVALID_ID: &str = "invalid_id";
    pub const INVALID_NAME: &str = "invalid_name";
    pub const INVALID_VERSION: &str = "invalid_version";
    pub const INVALID_AUTHOR: &str = "invalid_author";
    pub const INVALID_RESOURCE_REFERENCE: &str = "invalid_resource_reference";
    pub const INCOMPLETE_SKY_GROUP: &str = "incomplete_sky_group";
    pub const MISSING_RESOURCE: &str = "missing_resource";
    pub const PACKAGE_UNREADABLE: &str = "package_unreadable";
    pub const DUPLICATE_PACKAGE_ID: &str = "duplicate_package_id";
    pub const STOCK_ID_CONFLICT: &str = "stock_id_conflict";
    pub const DUPLICATE_DISPLAY_NAME: &str = "duplicate_display_name";
    pub const CATALOGUE_UNREADABLE: &str = "catalogue_unreadable";
    pub const CATALOGUE_INVALID: &str = "catalogue_invalid";
}

/// A single discovery finding.
///
/// `directory` is always the package directory as it appeared on disk, which
/// keeps a diagnostic actionable even when the manifest could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub directory: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
}

impl Diagnostic {
    /// Creates an error finding.
    pub fn error(
        code: &'static str,
        directory: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Error,
            code,
            message: message.into(),
            directory: directory.into(),
            package: None,
            field: None,
            resource: None,
        }
    }

    /// Creates a warning finding.
    pub fn warning(
        code: &'static str,
        directory: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Warning,
            code,
            message: message.into(),
            directory: directory.into(),
            package: None,
            field: None,
            resource: None,
        }
    }

    /// Attaches the stable package identity, once it is known.
    #[must_use]
    pub fn with_package(mut self, package: impl Into<String>) -> Self {
        self.package = Some(package.into());
        self
    }

    /// Attaches the manifest field or resource key involved.
    #[must_use]
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// Attaches the referenced resource name.
    #[must_use]
    pub fn with_resource(mut self, resource: impl Into<String>) -> Self {
        self.resource = Some(resource.into());
        self
    }

    /// `true` when the finding excludes the package.
    #[must_use]
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}
