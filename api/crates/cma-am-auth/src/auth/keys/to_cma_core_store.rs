//! Definitions that move to `cma-core-store`.

use super::*;

/// One selectable platform service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableService {
    pub id: ServiceId,
    pub catalog_id: String,
    pub name: String,
    pub description: Option<String>,
}
