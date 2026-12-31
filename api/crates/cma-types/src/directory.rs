//! Read-only identity directory backed by an explicit store port.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("directory_spec.rs");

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
#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures directory_query_validation(self, r)))]
    pub fn validate(&self) -> Result<(), CoreError> {
        use crate::paging::validation::{directory, DirectoryError};
        let cursor = self.page.cursor.as_ref().map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: (&[u8]) => ensures out@ == vstd::utf8::encode_utf8(value@)))]
            |value: &String| value.as_str().as_bytes(),
        );
        let text: Option<(usize, usize)> = self.text.as_ref().map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: (usize, usize) => ensures out.0 == vstd::utf8::encode_utf8(value@).len(),
                (out.1 != 0) == crate::text::has_non_whitespace(value@)))]
            |value: &String| {
                let value = value.as_str();
                (crate::text::byte_len(value), if crate::text::nonblank(value) { 1 } else { 0 })
            },
        );
        match directory(self.page.limit, cursor, text) {
            Ok(()) => Ok(()),
            Err(DirectoryError::Page(error)) => Err(crate::paging::page_refusal::page_error(error)),
            Err(DirectoryError::Text) => Err(CoreError::InvalidRequest(
                "directory text must contain between 1 and 128 bytes".to_owned(),
            )),
        }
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
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PublicIdentity { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PublicIdentity { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RegisteredUser { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RegisteredUser { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for DirectoryQuery { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for DirectoryQuery { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
