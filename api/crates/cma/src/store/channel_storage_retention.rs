pub(super) use cma_core_store::channel_storage_retention::{
    has_marker, required, root_allocation_filter,
};

#[cfg(test)]
mod tests {
    use super::*;
    use cma_account::sandbox_claims::exclude_markers;
    use mongodb::bson::doc;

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
