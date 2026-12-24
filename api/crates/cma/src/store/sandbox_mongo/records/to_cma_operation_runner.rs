//! Definitions that move to `cma-operation-runner`.

use super::*;

pub(in crate::store) fn require_version(document: &Document) -> Result<(), String> {
    cma_am_mongo_primitives::require_version(document, DOCUMENT_SCHEMA_VERSION)
}
