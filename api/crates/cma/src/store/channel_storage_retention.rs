//! Generic deletion cannot consume a Channel root's retained recovery records.
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection, Database,
};

mod to_cma_account;
pub(super) use to_cma_account::exclude_markers;
mod to_cma_core_store;
pub(super) use to_cma_core_store::required;
pub(super) use to_cma_core_store::root_allocation_filter;
use to_cma_core_store::MARKERS;

pub(super) fn has_marker(document: &Document) -> bool {
    MARKERS.iter().any(|field| document.contains_key(field))
}
