#[cfg(test)]
pub(super) use cma_core_store::channel_storage_retention::has_marker;
use cma_core_store::channel_storage_retention::MARKERS;
pub(super) use cma_core_store::channel_storage_retention::{required, root_allocation_filter};
use mongodb::bson::{doc, Document};

pub(super) fn exclude_markers(filter: &mut Document) {
    for field in MARKERS {
        filter.insert(field, doc! {"$exists": false});
    }
}
