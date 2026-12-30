use super::*;
const DOCUMENT_SCHEMA_VERSION: i64 = 1;

fn decode(row: &Document) -> Option<CommandReconcileHead> {
    super::decode(row, DOCUMENT_SCHEMA_VERSION)
}

fn row() -> Document {
    doc! { "_id": "agt_hint", "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    "status": "working", "record": { "conversation": {
        "last_seq": 18_i64, "runtime_generation": 2_i64, "active_turn": 7_i64
    } } }
}

#[test]
fn idle_conversation_keeps_its_parent_for_prompt_placement() {
    let parent = "fixture-parent";
    for generation in [None, Some(2_u64)] {
        let conversation: layer2_core::sandbox::ConversationState =
            mongodb::bson::deserialize_from_document(doc! {
                "last_seq": 18_i64, "runtime_generation": generation.map(|v| v as i64)
            })
            .unwrap();
        let conversation = mongodb::bson::serialize_to_document(&conversation).unwrap();
        assert!(!conversation.contains_key("active_turn"));
        let document = doc! {
            "_id": "agt_idle", "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "status": "ready", "sandbox_id": parent,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(parent)),
            "record": { "sandbox_id": parent, "conversation": conversation }
        };
        let head = decode(&document).expect("idle Agent must retain its scheduling hint");
        assert_eq!(head.status, AgentStatus::Ready);
        assert_eq!(head.active_turn, None);
        assert_eq!(head.runtime_generation, generation);
        assert_eq!(head.sandbox_id.unwrap().as_str(), parent);
    }
}

#[test]
fn placement_hint_requires_matching_parent_and_shard() {
    let mut document = row();
    let id = "fixture-parent";
    assert_eq!(decode(&document).unwrap().sandbox_id, None);
    document.insert("sandbox_id", id);
    document.insert("shard_id", i64::from(layer2_core::sandbox_shard_id(id)));
    document
        .get_document_mut("record")
        .unwrap()
        .insert("sandbox_id", "other-parent");
    assert_eq!(decode(&document).unwrap().sandbox_id, None);
    document
        .get_document_mut("record")
        .unwrap()
        .insert("sandbox_id", id);
    assert_eq!(decode(&document).unwrap().sandbox_id.unwrap().as_str(), id);
    document.insert("shard_id", -1_i64);
    assert_eq!(decode(&document).unwrap().sandbox_id, None);
}

#[test]
fn projection_accepts_known_statuses_and_explicit_null_optional_fields() {
    for (status, live) in [("working", true), ("paused", true), ("stopped", false)] {
        let mut document = row();
        document.insert("status", status);
        let head = decode(&document).unwrap();
        assert_eq!(head.last_seq, 18);
        assert_eq!(head.runtime_generation, Some(2));
        assert_eq!(head.active_turn, Some(7));
        assert_eq!(head.status.is_live(), live);
    }
    let mut document = row();
    let conversation = document
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("conversation")
        .unwrap();
    conversation.insert("runtime_generation", Bson::Null);
    conversation.insert("active_turn", Bson::Null);
    let head = decode(&document).unwrap();
    assert_eq!(head.runtime_generation, None);
    assert_eq!(head.active_turn, None);
}

#[test]
fn external_approval_and_native_waits_require_immediate_reconciliation() {
    let mut document = row();
    assert!(decode(&document).unwrap().working_without_approval);
    for status in ["waiting_approval", "paused", "stopped"] {
        document.insert("status", status);
        assert!(!decode(&document).unwrap().working_without_approval);
    }
    document.insert("status", "working");
    document
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("conversation")
        .unwrap()
        .insert("turn_timeout", doc! { "approval": {} });
    assert!(!decode(&document).unwrap().working_without_approval);
}

#[test]
fn missing_wrong_typed_negative_or_unknown_fields_cannot_skip_reconciliation() {
    for field in ["_id", "status", "document_schema_version", "record"] {
        let mut document = row();
        document.remove(field);
        assert!(decode(&document).is_none(), "missing {field}");
        let mut document = row();
        document.insert(field, false);
        assert!(decode(&document).is_none(), "mistyped {field}");
    }
    for field in ["last_seq", "runtime_generation", "active_turn"] {
        for value in [
            None,
            Some(Bson::String("2".into())),
            Some(Bson::Int64(-1)),
            Some(Bson::Double(2.0)),
        ] {
            let mut document = row();
            let conversation = document
                .get_document_mut("record")
                .unwrap()
                .get_document_mut("conversation")
                .unwrap();
            conversation.remove(field);
            let required_or_present = field == "last_seq" || value.is_some();
            if let Some(value) = value {
                conversation.insert(field, value);
            }
            assert_eq!(decode(&document).is_none(), required_or_present, "{field}");
        }
    }
    let mut document = row();
    document.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION + 1);
    assert!(decode(&document).is_none());
    let mut document = row();
    document.insert("status", "future_status");
    assert!(decode(&document).is_none());
}

#[tokio::test]
async fn head_scan_validates_before_querying_and_keeps_cursor_order() {
    use std::cell::RefCell;

    let calls = RefCell::new(Vec::new());
    let mut requested = Vec::new();
    for count in [0, 51, 50] {
        requested.resize_with(count, || AgentId("agt_hint".into()));
        let result = read_with(&requested, DOCUMENT_SCHEMA_VERSION, async |ids| {
            calls.borrow_mut().push(("find", ids.len()));
            let mut malformed = row();
            malformed.remove("_id");
            let mut second = row();
            second.insert("_id", "agt_second");
            let source = [row(), malformed, second];
            Ok(futures_util::stream::iter(
                source.into_iter().enumerate().map(|(index, document)| {
                    calls.borrow_mut().push(("row", index));
                    Ok(document)
                }),
            ))
        })
        .await;
        match count {
            0 => assert!(result.unwrap().is_empty()),
            51 => assert_eq!(
                result.unwrap_err().code(),
                CommandLedgerError::Invalid.code()
            ),
            50 => {
                let ids: Vec<_> = result
                    .unwrap()
                    .into_iter()
                    .map(|head| head.agent_id.0)
                    .collect();
                assert_eq!(ids, ["agt_hint", "agt_second"]);
            }
            _ => unreachable!(),
        }
    }
    assert_eq!(
        calls.into_inner(),
        [("find", 50), ("row", 0), ("row", 1), ("row", 2)]
    );
}

#[tokio::test]
async fn head_scan_discards_partial_results_on_cursor_failure() {
    let result = read_with(&[AgentId("agt_hint".into())], 1, async |_| {
        Ok(futures_util::stream::iter([
            Ok(row()),
            Err(Error::custom("synthetic cursor failure")),
        ]))
    })
    .await;
    assert_eq!(
        result.unwrap_err().code(),
        CommandLedgerError::Unavailable.code()
    );

    let failure = read_with::<futures_util::stream::Empty<Result<Document, Error>>>(
        &[AgentId("agt_hint".into())],
        1,
        async |_| Err(Error::custom("synthetic find failure")),
    )
    .await;
    assert_eq!(
        failure.unwrap_err().code(),
        CommandLedgerError::Unavailable.code()
    );
}
