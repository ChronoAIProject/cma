use cma_core_store::turn_timeout_purge::{
    agent_filter, row_disposition,
    rules::{decoded_row_matches, RowDisposition, TimeoutShape},
    timeout_shape,
};
use mongodb::bson::{doc, Bson, Document};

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
fn every_stored_timeout_shape_keeps_its_own_name() {
    let name = |shape| match shape {
        TimeoutShape::Absent => "absent",
        TimeoutShape::Invalid => "invalid",
        TimeoutShape::Present => "present",
    };
    let check = |record: Bson, shape: &str, answer: RowDisposition, case: &str| {
        let row = doc! {"sandbox_id": "sbx-a", "record": record};
        assert_eq!(name(timeout_shape(&row)), shape, "{case}");
        assert_eq!(row_disposition(&row, "sbx-a"), answer, "{case}");
    };
    // Without a record there is no timeout, and the missing Sandbox ID refuses the row.
    assert_eq!(name(timeout_shape(&Document::new())), "absent");
    let record = |conversation: Bson| {
        Bson::Document(doc! {"sandbox_id": "sbx-a", "conversation": conversation})
    };
    check(
        Bson::Document(doc! {"sandbox_id": "sbx-a"}),
        "absent",
        RowDisposition::Allow,
        "no conversation",
    );
    check(
        record(Bson::Document(doc! {"title": "kept"})),
        "absent",
        RowDisposition::Allow,
        "no timeout",
    );
    check(
        record(Bson::Document(
            doc! {"turn_timeout": {"sandbox_id": "sbx-a", "phase": "terminal"}},
        )),
        "present",
        RowDisposition::Decode,
        "stored timeout document",
    );
    for (kind, value) in super::bson_values::every_value() {
        if kind != "Document" {
            check(
                record(value.clone()),
                "invalid",
                RowDisposition::Refuse,
                &format!("conversation as {kind}"),
            );
        }
        let (shape, answer) = if kind == "Null" {
            ("invalid", RowDisposition::Refuse)
        } else {
            ("present", RowDisposition::Decode)
        };
        check(
            record(Bson::Document(doc! {"turn_timeout": value})),
            shape,
            answer,
            &format!("timeout as {kind}"),
        );
    }
}

#[test]
fn purge_decoded_agent_requires_sandbox_and_timeout() {
    assert!(decoded_row_matches("sbx-a", "sbx-a", true));
    assert!(!decoded_row_matches("sbx-a", "sbx-b", true));
    assert!(!decoded_row_matches("sbx-a", "sbx-a", false));
}
