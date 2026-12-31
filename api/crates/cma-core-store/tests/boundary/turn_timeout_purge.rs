use cma_core_store::turn_timeout_purge::{
    agent_filter, row_disposition,
    rules::{decoded_row_matches, RowDisposition},
};
use mongodb::bson::{doc, Document};

#[test]
fn purge_read_checks_both_sandbox_addresses() {
    assert_eq!(
        agent_filter("sbx-a"),
        doc! {"$or": [{"sandbox_id": "sbx-a"}, {"record.sandbox_id": "sbx-a"}]},
    );
}

#[test]
fn purge_row_refuses_malformed_or_disagreeing_evidence() {
    for row in [
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a"}},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":{}}},
    ] {
        assert_eq!(row_disposition(&row, "sbx-a"), RowDisposition::Allow);
    }

    for invalid in [
        Document::new(),
        doc! {"sandbox_id":"sbx-a", "record":null},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-b"}},
        doc! {"sandbox_id":"sbx-b", "record":{"sandbox_id":"sbx-a"}},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":null}},
        doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":{"turn_timeout":null}}},
    ] {
        assert_eq!(row_disposition(&invalid, "sbx-a"), RowDisposition::Refuse);
    }

    let timeout = doc! {"sandbox_id":"sbx-a", "record":{"sandbox_id":"sbx-a", "conversation":{"turn_timeout":"invalid decoded shape"}}};
    assert_eq!(row_disposition(&timeout, "sbx-a"), RowDisposition::Decode);
}

#[test]
fn purge_decoded_agent_requires_sandbox_and_timeout() {
    assert!(decoded_row_matches("sbx-a", "sbx-a", true));
    assert!(!decoded_row_matches("sbx-a", "sbx-b", true));
    assert!(!decoded_row_matches("sbx-a", "sbx-a", false));
}
