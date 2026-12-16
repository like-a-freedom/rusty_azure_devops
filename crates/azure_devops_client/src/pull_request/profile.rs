//! REST profiles for the pull request surface.
//!
//! Services defaults to 7.1 and Azure DevOps Server defaults to 6.0. Explicit
//! `7.0` and `7.1` overrides are accepted, matching the parent SRS. Every
//! endpoint family asks this profile for its pinned api-version.

use url::Url;

/// Documented encoding for clearing auto-complete on a pull request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoCompleteClearEncoding {
    /// Set `autoCompleteSetBy.id` to `Guid.Empty` (`00000000-0000-0000-0000-000000000000`).
    NilGuid,
}

/// Verified per-profile write capabilities for pull request lifecycle mutations.
///
/// Capabilities are never inferred from newer profiles; each API version records
/// its own documented contract or sanitized exchange evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrProfileCapabilities {
    /// Whether `PATCH {"isDraft": bool}` is verified for this profile.
    pub draft_toggle: bool,
    /// Whether `PATCH {"autoCompleteSetBy": {"id": caller}, "completionOptions": ...}` is verified.
    pub auto_complete_enable: bool,
    /// Documented encoding to clear `autoCompleteSetBy`, or `None` when unsupported.
    pub auto_complete_clear: Option<AutoCompleteClearEncoding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PrApiVersion {
    V6_0,
    V7_0,
    V7_1,
}

impl PrApiVersion {
    pub const SUPPORTED: [PrApiVersion; 3] = [Self::V6_0, Self::V7_0, Self::V7_1];

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.split('-').next()?.trim() {
            "6.0" => Some(Self::V6_0),
            "7.0" => Some(Self::V7_0),
            "7.1" => Some(Self::V7_1),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0",
            Self::V7_0 => "7.0",
            Self::V7_1 => "7.1",
        }
    }

    /// Git, WIT, work-item and reviewer endpoints.
    pub fn major_minor(self) -> &'static str {
        self.as_str()
    }

    /// Policy evaluations are served by a preview route on Services 7.1.
    pub fn policy_evaluations(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0-preview.1",
            Self::V7_0 => "7.0-preview.1",
            Self::V7_1 => "7.1-preview.1",
        }
    }

    /// Pull request statuses were preview on 6.0 and graduated in 7.0.
    pub fn pull_request_statuses(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0-preview.1",
            Self::V7_0 => "7.0",
            Self::V7_1 => "7.1",
        }
    }

    /// connectionData is served by the preview route on every profile.
    pub fn connection_data(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0-preview.1",
            Self::V7_0 => "7.0-preview.1",
            Self::V7_1 => "7.1-preview.1",
        }
    }

    /// Verified lifecycle write capabilities for this API profile.
    ///
    /// Provenance: Microsoft Azure DevOps REST API `git/pull-requests/update`
    /// (`6.0`, `7.0`, `7.1`): `isDraft` boolean toggle, `autoCompleteSetBy.id`
    /// set to the caller GUID with `completionOptions`, and `autoCompleteSetBy.id`
    /// set to `Guid.Empty` (`00000000-0000-0000-0000-000000000000`) to cancel
    /// auto-complete.
    pub const fn capabilities(self) -> PrProfileCapabilities {
        match self {
            Self::V6_0 | Self::V7_0 | Self::V7_1 => PrProfileCapabilities {
                draft_toggle: true,
                auto_complete_enable: true,
                auto_complete_clear: Some(AutoCompleteClearEncoding::NilGuid),
            },
        }
    }
}

pub(crate) fn default_api_version(endpoint: &Url) -> PrApiVersion {
    match endpoint.host_str() {
        Some(host) if is_cloud_host(host) => PrApiVersion::V7_1,
        _ => PrApiVersion::V6_0,
    }
}

pub(crate) fn is_cloud_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("dev.azure.com")
        || host.to_ascii_lowercase().ends_with(".visualstudio.com")
}

pub(crate) fn has_collection_segment(endpoint: &Url) -> bool {
    let path = endpoint.path().to_lowercase();
    path.contains("/tfs/") || path.contains("/defaultcollection")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_and_pin_endpoint_families() {
        assert_eq!(PrApiVersion::parse("6.0"), Some(PrApiVersion::V6_0));
        assert_eq!(PrApiVersion::parse("7.0"), Some(PrApiVersion::V7_0));
        assert_eq!(PrApiVersion::parse("7.1"), Some(PrApiVersion::V7_1));
        assert_eq!(
            PrApiVersion::parse("7.1-preview.1"),
            Some(PrApiVersion::V7_1)
        );
        assert_eq!(PrApiVersion::parse("5.0"), None);
        assert_eq!(PrApiVersion::V7_1.major_minor(), "7.1");
        assert_eq!(PrApiVersion::V7_1.policy_evaluations(), "7.1-preview.1");
        assert_eq!(PrApiVersion::V6_0.connection_data(), "6.0-preview.1");
        assert_eq!(PrApiVersion::V6_0.pull_request_statuses(), "6.0-preview.1");
        assert_eq!(PrApiVersion::V7_0.pull_request_statuses(), "7.0");
        assert_eq!(PrApiVersion::V7_1.pull_request_statuses(), "7.1");
    }

    #[test]
    fn default_profile_depends_on_the_host() {
        let cloud = Url::parse("https://dev.azure.com/demo").unwrap();
        let server = Url::parse("https://tfs.example.com/tfs/DefaultCollection").unwrap();
        assert_eq!(default_api_version(&cloud), PrApiVersion::V7_1);
        assert_eq!(default_api_version(&server), PrApiVersion::V6_0);
    }
}
