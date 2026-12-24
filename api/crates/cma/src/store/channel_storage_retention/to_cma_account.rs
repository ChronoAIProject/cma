//! Definitions that move to `cma-account`.

use super::*;

pub(in super::super) fn exclude_markers(filter: &mut Document) {
    for field in MARKERS {
        filter.insert(*field, doc! {"$exists": false});
    }
}
