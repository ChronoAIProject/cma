use cma_core_store::workspace_worker_store::due_page::{due_page_filter, rules::*};
use layer2_core::ids::WorkspaceId;
use mongodb::bson::{doc, Bson};

#[test]
fn a_due_page_keeps_its_bounds_and_position() {
    for (requested, limit) in [(0, None), (1, Some(1)), (200, Some(200)), (201, None)] {
        assert_eq!(due_page_limit(requested, 200), limit);
    }
    assert!(search_starts_over(None));
    assert!(!search_starts_over(Some(("now", "wks_a"))));
    assert!(search_is_empty(None, true) && !search_is_empty(None, false));
    assert!(!search_is_empty(Some(("now", "wks_a")), true));
    for (read, limit, last) in [
        (0, 1, true),
        (0, 2, false),
        (1, 2, true),
        (2, 2, false),
        (0, 0, false),
        (65_534, u16::MAX, true),
    ] {
        assert_eq!(row_fills_the_page(read, limit), last);
    }
}

#[test]
fn a_due_page_selects_unleased_and_expired_work_after_its_position() {
    let due = doc! {
        "document_schema_version": 1_i64,
        "work_pending": true,
        "work_ready_at": {"$lte": "now"},
        "$or": [
            {"work_lease_expires_at": Bson::Null},
            {"work_lease_expires_at": {"$lte": "now"}},
        ],
    };
    let first = cma_core_store::work_schema::envelope::query(due);
    assert_eq!(
        due_page_filter("now", None).to_vec().unwrap(),
        first.to_vec().unwrap()
    );
    let key = ("earlier".to_owned(), WorkspaceId("wks_a".into()));
    assert_eq!(
        due_page_filter("now", Some(&key)),
        doc! {"$and": [first, {"$or": [
            {"work_ready_at": {"$gt": "earlier"}},
            {"work_ready_at": "earlier", "_id": {"$gt": "wks_a"}},
        ]}]}
    );
}
