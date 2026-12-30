//! Bounded query parsing retained for resource routes introduced after #802.

use serde::Deserialize;

use crate::{page_limit, CoreError, PageRequest, DEFAULT_PAGE_SIZE};

/// Optional page values accepted at the HTTP boundary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageParams {
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

impl PageParams {
    // formal: core — Use the caller's limit or the shared default before constructing the page request. | request_rules::page_limit
    pub fn into_request(self) -> Result<PageRequest, CoreError> {
        PageRequest::new(page_limit(self.limit, DEFAULT_PAGE_SIZE), self.cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_bounds_are_owned_by_the_core() {
        assert_eq!(
            PageParams::default().into_request().unwrap().limit,
            DEFAULT_PAGE_SIZE
        );
        assert!(PageParams {
            limit: Some(0),
            cursor: None,
        }
        .into_request()
        .is_err());
    }
}
