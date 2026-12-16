//! Authenticated identity resolution through `connectionData`.

use serde::Deserialize;

use super::models::IdentityRef;
use super::{PrClientError, PrClientErrorKind};

/// The identity GUID of the authenticated user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityId(String);

impl IdentityId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectionDataRecord {
    #[serde(default)]
    pub authenticated_user: Option<IdentityRef>,
}

pub(crate) fn identity_from_connection_data(
    record: ConnectionDataRecord,
) -> Result<IdentityId, PrClientError> {
    let id = record
        .authenticated_user
        .map(|user| user.id)
        .unwrap_or_default();
    let id = id.trim();
    if id.is_empty() {
        return Err(PrClientError::new(
            PrClientErrorKind::IdentityUnavailable,
            "connectionData did not report the authenticated user",
        ));
    }
    Ok(IdentityId::new(id.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_identity_is_classified() {
        let error = identity_from_connection_data(ConnectionDataRecord::default()).unwrap_err();
        assert_eq!(error.kind(), PrClientErrorKind::IdentityUnavailable);
    }

    #[test]
    fn identity_is_trimmed() {
        let record = ConnectionDataRecord {
            authenticated_user: Some(IdentityRef {
                id: " 20000000-0000-4000-8000-000000000001 ".to_string(),
                ..IdentityRef::default()
            }),
        };
        assert_eq!(
            identity_from_connection_data(record).unwrap().as_str(),
            "20000000-0000-4000-8000-000000000001"
        );
    }
}
