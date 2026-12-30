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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_retention_uses_historical_bson_presence_and_exact_filter() {
        assert_eq!(
            root_allocation_filter(),
            doc! { "$or": [
                { "creates_sandbox": true },
                { "record.placement.kind": { "$nin": ["reuse_parent", "existing_agent"] } },
                { "sandbox_admission": { "$exists": true } },
            ] }
        );
        let mut filter = doc! {"_id": "sbx_fixture"};
        let fields = [
            "channel_creation",
            "channel_provisioning",
            "channel_home_provenance",
            "channel_home_prepare_evidence",
            "channel_retirement",
            "channel_storage_retention",
            "channel_history_seal",
            "channel_retirement_finalization",
        ];
        for field in fields {
            assert!(has_marker(&doc! {field: null}));
        }
        assert!(!has_marker(
            &doc! {"channel_history_seal_sha256": "fixture"}
        ));
        exclude_markers(&mut filter);
        assert_eq!(filter.len(), 9);
        assert_eq!(filter.get_str("_id").unwrap(), "sbx_fixture");
        for field in fields {
            assert_eq!(
                filter.get_document(field).unwrap(),
                &doc! {"$exists": false}
            );
        }
    }
}
