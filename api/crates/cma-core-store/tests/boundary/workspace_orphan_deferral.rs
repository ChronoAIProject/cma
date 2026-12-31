use cma_core_store::workspace_orphan_deferral::{
    orphan_retry_at,
    rules::{orphan_next_revision, orphan_parent, OrphanParent},
};
use mongodb::bson::doc;

#[test]
fn orphan_deferral_keeps_its_parent_gate_and_server_clock() {
    assert_eq!(orphan_parent("owner", None), OrphanParent::Missing);
    assert_eq!(
        orphan_parent("owner", Some("other")),
        OrphanParent::ForeignOwner
    );
    assert_eq!(orphan_parent("owner", Some("owner")), OrphanParent::Present);
    assert_eq!(orphan_next_revision(7), Some(8));
    assert_eq!(orphan_next_revision(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(orphan_next_revision(i64::MAX), None);
    assert_eq!(
        orphan_retry_at(),
        doc! {"$dateToString": {
            "date": {"$dateAdd": {"startDate": "$$NOW", "unit": "second", "amount": 30_i64}},
            "format": "%Y-%m-%dT%H:%M:%SZ", "timezone": "UTC",
        }}
    );
}
