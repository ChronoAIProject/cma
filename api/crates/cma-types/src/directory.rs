//! Read-only identity directory backed by an explicit store port.

use serde::{Deserialize, Serialize};

use crate::{CoreError, PageRequest, SubjectId};

/// Public identity fields safe to return from CMA.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PublicIdentity {
    pub subject: SubjectId,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
}

/// Directory record with its CMA observation timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RegisteredUser {
    pub identity: PublicIdentity,
    pub first_seen_at: String,
    pub last_seen_at: String,
}

/// Bounded, opaque directory query.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct DirectoryQuery {
    #[cfg_attr(not(verus_keep_ghost), serde(flatten))]
    pub page: PageRequest,
    pub text: Option<String>,
}

impl DirectoryQuery {
    /// Keep search allocation and store work bounded before reaching an adapter.
    // formal: core — Check the page before the optional nonblank search of at most 128 bytes. | paging::validation::directory
    pub fn validate(&self) -> Result<(), CoreError> {
        use crate::paging::validation::{directory, DirectoryError};
        directory(
            self.page.limit,
            self.page.cursor.as_deref().map(str::as_bytes),
            self.text
                .as_ref()
                .map(|text| (text.len(), text.trim().len())),
        )
        .map_err(|error| match error {
            DirectoryError::Page(error) => crate::paging::page_refusal::page_error(error),
            DirectoryError::Text => CoreError::InvalidRequest(
                "directory text must contain between 1 and 128 bytes".into(),
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_queries_are_bounded() {
        assert!(DirectoryQuery::default().validate().is_ok());
        assert!(DirectoryQuery {
            page: PageRequest {
                limit: 0,
                cursor: None
            },
            text: None,
        }
        .validate()
        .is_err());
        assert!(DirectoryQuery {
            page: PageRequest::default(),
            text: Some(" ".into()),
        }
        .validate()
        .is_err());
    }
}
