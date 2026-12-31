//! Bounded cursor paging shared by retained store ports.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("paging_spec.rs");
use serde::{Deserialize, Serialize};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_PAGE_SIZE: u32 = 50;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_SIZE: u32 = 200;

/// One bounded store request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PageRequest {
    pub limit: u32,
    pub cursor: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl PageRequest {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures page_request_result(limit, cursor, r)))]
    pub fn new(limit: u32, cursor: Option<String>) -> Result<Self, crate::CoreError> {
        let cursor_bytes = cursor.as_ref().map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: (&[u8]) => ensures out@ == vstd::utf8::encode_utf8(value@)))]
            |value: &String| value.as_str().as_bytes(),
        );
        match validation::page(limit, cursor_bytes) {
            Ok((limit, _)) => Ok(Self { limit, cursor }),
            Err(error) => Err(page_refusal::page_error(error)),
        }
    }
}

pub(crate) mod validation;

pub(crate) mod page_refusal {
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;

    use super::validation::PageError;

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures super::paging_core_refusal(error, r)))]
    pub fn page_error(error: PageError) -> crate::CoreError {
        crate::CoreError::InvalidRequest(paging_refusal_text(error).to_owned())
    }

    // Keep the static limit refusal in sync with the validation bound.
    const _: () = assert!(super::MAX_PAGE_SIZE == 200);

    // Rule — Select the exact public text for each paging refusal at the limit of 200.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures super::paging_refusal_message(error, r)))]
    pub fn paging_refusal_text(error: PageError) -> &'static str {
        match error {
            PageError::Limit => "page limit must be between 1 and 200",
            PageError::Cursor => "page cursor must not be empty",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Default for PageRequest {
    // Projection — The first PageRequest uses the documented default and no cursor.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures first_page(r)))]
    fn default() -> Self {
        Self {
            limit: DEFAULT_PAGE_SIZE,
            cursor: None,
        }
    }
}

/// One page and the opaque cursor for the following page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<T> Page<T> {
    // Projection — The Page constructor preserves items and the next cursor.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures same_page(items, next_cursor, r)))]
    pub fn new(items: Vec<T>, next_cursor: Option<String>) -> Self {
        Self { items, next_cursor }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PageRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PageRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<T: serde::Serialize> serde::Serialize for Page<T> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for Page<T> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
