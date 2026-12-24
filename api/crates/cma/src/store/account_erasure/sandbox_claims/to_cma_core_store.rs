//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) const FIELD: &str = "account_erasure_claim_v1";

pub(in crate::store) fn without_claim(mut filter: Document) -> Document {
    filter.insert(FIELD, doc! {"$exists": false});
    filter
}
