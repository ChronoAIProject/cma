use cma_operation_runner::agent_ownership::{records, OwnershipError, OwnershipToken};
use cma_types::AgentId;
use mongodb::bson::{doc, DateTime, Document};

fn require_test_version(row: &Document) -> Result<(), String> {
    match row.get_i64("document_schema_version") {
        Ok(3) => Ok(()),
        _ => Err("wrong schema".into()),
    }
}

#[test]
fn owner_read_preserves_refusal_priority() {
    assert_eq!(
        records::owner_from(&doc! {}, require_test_version),
        Err(OwnershipError::Invalid("wrong schema".into())),
    );
    let mut row = doc! {
        "document_schema_version": 3_i64,
        "_id": "agent",
        "instance_id": "member",
        "epoch": 0_i64,
        "protocol": 2_i64,
    };
    assert_eq!(
        records::owner_from(&row, require_test_version),
        Err(OwnershipError::Invalid("invalid ownership token".into())),
    );
    row.insert("epoch", 1_i64);
    assert_eq!(
        records::owner_from(&row, require_test_version),
        Err(OwnershipError::IncompatibleProtocol),
    );
    row.insert("protocol", 1_i64);
    row.insert("expires_at", DateTime::from_millis(41));
    let lease = records::owner_from(&row, require_test_version).unwrap();
    assert_eq!(
        lease.token,
        OwnershipToken {
            agent_id: AgentId("agent".into()),
            instance_id: "member".into(),
            epoch: 1,
            protocol: 1,
        },
    );
    assert_eq!(lease.expires_at_ms, 41);
}

#[test]
fn owner_filter_preserves_signed_epoch_and_refusal_priority() {
    let mut token = OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        epoch: 0,
        protocol: 2,
    };
    assert_eq!(
        records::token_filter(&token),
        Err(OwnershipError::IncompatibleProtocol),
    );
    token.protocol = 1;
    assert_eq!(records::token_filter(&token), Err(OwnershipError::Stale));
    token.epoch = i64::MAX as u64 + 1;
    assert_eq!(
        records::token_filter(&token),
        Err(OwnershipError::Invalid(
            i64::try_from(token.epoch).unwrap_err().to_string(),
        )),
    );
    token.epoch = i64::MAX as u64;
    assert_eq!(
        records::token_filter(&token).unwrap(),
        doc! {
            "_id": "agent", "instance_id": "member", "protocol": 1_i64,
            "epoch": i64::MAX, "$expr": {"$gt": ["$expires_at", "$$NOW"]},
        },
    );
}

#[test]
fn member_record_validates_the_exact_instance_and_relay() {
    let mut row = doc! {
        "document_schema_version": 3_i64,
        "_id": "é".repeat(64),
        "protocol": 1_i64,
        "relay_address": "https://example.test/",
        "expires_at": DateTime::from_millis(81),
        "draining": false,
        "owned_agents": 2_i64,
        "max_owned_agents": 1_i64,
    };
    let member = records::member_from(&row, require_test_version).unwrap();
    assert_eq!(member.instance_id, "é".repeat(64));
    assert_eq!(member.relay_address, "https://example.test/");
    assert_eq!(member.owned_agents, 2);
    row.insert("_id", "é".repeat(65));
    row.insert("relay_address", "invalid url");
    assert_eq!(
        records::member_from(&row, require_test_version),
        Err(OwnershipError::Invalid("invalid instance identity".into())),
    );
    row.insert("_id", "member");
    assert_eq!(
        records::member_from(&row, require_test_version),
        Err(OwnershipError::Invalid("relay address".into())),
    );
    for bad in [
        "https://example.test/path",
        "https://example.test/?",
        "https://example.test/#",
        "https://user@example.test/",
        "https://user:pass@example.test/",
        "ftp://example.test/",
    ] {
        row.insert("relay_address", bad);
        assert_eq!(
            records::member_from(&row, require_test_version),
            Err(OwnershipError::Invalid(
                "invalid membership configuration".into()
            )),
        );
    }
    row.insert("relay_address", "https://example.test/");
    row.insert("max_owned_agents", 0_i64);
    assert_eq!(
        records::member_from(&row, require_test_version),
        Err(OwnershipError::Invalid(
            "invalid membership configuration".into()
        )),
    );
}

#[test]
fn receiver_diagnostics_requires_explicit_boolean_text() {
    use cma_operation_runner::agent_ownership::record_rules::{
        receiver_diagnostics_mode, ReceiverDiagnosticsMode::*, ReceiverDiagnosticsSetting::*,
    };

    for (setting, expected) in [
        (Absent, Disabled),
        (Text("true"), Enabled),
        (Text("false"), Disabled),
        (Text("TRUE"), Invalid),
        (Text("false "), Invalid),
        (Text(" true"), Invalid),
        (Text("１"), Invalid),
        (Text("1"), Invalid),
        (Text(""), Invalid),
        (NonUnicode, Invalid),
    ] {
        assert_eq!(receiver_diagnostics_mode(setting), expected);
    }
}
