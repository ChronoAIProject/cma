use cma_core_store::agent_log_codec::{log_document, log_id, read_entry};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{doc, Bson};

#[test]
fn log_key_keeps_twenty_digits_and_the_original_agent_id() {
    let agent = AgentId("agt_北:one".into());
    assert_eq!(log_id(&agent, 0), "agt_北:one:00000000000000000000");
    assert_eq!(log_id(&agent, 9), "agt_北:one:00000000000000000009");
    assert_eq!(log_id(&agent, 10), "agt_北:one:00000000000000000010");
    assert_eq!(log_id(&agent, u64::MAX), "agt_北:one:18446744073709551615");
}

#[test]
fn log_record_requires_every_mirrored_field_with_its_stored_type() {
    let row = doc! {
        "_id": "agt_codec:09223372036854775807",
        "document_schema_version": 1_i64,
        "agent_id": "agt_codec",
        "seq": i64::MAX,
        "record": {
            "agent_id": "agt_codec",
            "seq": i64::MAX,
            "appended_at": "2026-09-05T00:00:01Z",
            "kind": { "type": "deleted" },
        },
    };
    let mut entry = AgentLogEntry {
        agent_id: AgentId("agt_codec".into()),
        seq: i64::MAX as u64,
        appended_at: "2026-09-05T00:00:01Z".into(),
        kind: AgentLogKind::Deleted,
    };
    assert_eq!(
        log_document(&entry).unwrap().to_vec().unwrap(),
        row.to_vec().unwrap()
    );
    assert_eq!(read_entry(&row).unwrap(), entry);

    for (field, value) in [
        ("_id", Bson::String("agt_codec:09223372036854775806".into())),
        ("agent_id", Bson::String("agt_other".into())),
        ("seq", Bson::Int64(i64::MAX - 1)),
        ("seq", Bson::String("9223372036854775807".into())),
    ] {
        let mut inconsistent = row.clone();
        inconsistent.insert(field, value);
        assert_eq!(
            read_entry(&inconsistent),
            Err(SandboxStoreError::Corrupt(
                "agent log query fields disagree with its record".into(),
            ))
        );
    }
    entry.seq += 1;
    assert_eq!(
        log_document(&entry),
        Err(SandboxStoreError::Corrupt(
            "agent log sequence exceeds the BSON integer range".into(),
        ))
    );
}
