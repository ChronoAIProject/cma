use cma_core_store::sandbox_storage::agent_records::{
    agent_document, lease_column, read_agent, shard_column, AgentRowRepairs,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause};
use layer2_core::sandbox::SandboxStoreError;
use mongodb::bson::{doc, Bson};

use cma_core_store::sandbox_storage::agent_records::rules::{
    agent_create, agent_lease_matches, agent_numbers_match, agent_state_matches, agent_texts_match,
    stored_shard_matches, turn_policy, AgentCreateRefusal, AgentNumbers, AgentTexts, HeldLease,
    LeaseColumn, StoredLease, StoredShard, TurnPolicyRefusal,
};

const TEXTS: [&str; 9] = [
    "agt_1", "usr_1", "sbx_1", "wsp_1", "wtr_1", "key", "print", "10:00", "10:01",
];

fn texts<T: Copy>(values: [T; 9]) -> AgentTexts<T> {
    let [id, owner, sandbox, workspace, worktree, creation_key, creation_fingerprint, updated_at, work_ready_at] =
        values;
    AgentTexts {
        id,
        owner,
        sandbox,
        workspace,
        worktree,
        creation_key,
        creation_fingerprint,
        updated_at,
        work_ready_at,
    }
}

#[test]
fn every_text_column_must_equal_the_agent() {
    let stored = TEXTS.map(Some);
    assert!(agent_texts_match(texts(stored), texts(TEXTS)));
    for column in 0..TEXTS.len() {
        for wrong in [None, Some("other"), Some("")] {
            let mut changed = stored;
            changed[column] = wrong;
            assert!(
                !agent_texts_match(texts(changed), texts(TEXTS)),
                "column {column} accepted {wrong:?}"
            );
        }
    }
}

#[test]
fn every_number_column_must_equal_the_agent() {
    let numbers = |[next_fence, revision, last_seq]: [Option<i64>; 3]| AgentNumbers {
        next_fence,
        revision,
        last_seq,
    };
    let value = AgentNumbers {
        next_fence: 4,
        revision: 9,
        last_seq: 0,
    };
    let stored = [Some(4), Some(9), Some(0)];
    assert!(agent_numbers_match(numbers(stored), value));
    for column in 0..stored.len() {
        for wrong in [None, Some(-1), Some(i64::MAX)] {
            let mut changed = stored;
            changed[column] = wrong;
            assert!(!agent_numbers_match(numbers(changed), value));
        }
    }
}

#[test]
fn a_lease_equals_its_columns_or_all_are_null() {
    let held = HeldLease {
        holder: "member-1",
        fence: 3,
        expires_at: "10:05",
    };
    let row = [
        LeaseColumn::Text("member-1"),
        LeaseColumn::Signed(3),
        LeaseColumn::Text("10:05"),
    ];
    let lease = |[holder, fence, expires_at]: [LeaseColumn<'static>; 3]| StoredLease {
        holder,
        fence,
        expires_at,
    };
    let empty = [LeaseColumn::Null; 3];
    assert!(agent_lease_matches(lease(row), Some(held)));
    assert!(agent_lease_matches(lease(empty), None));
    assert!(!agent_lease_matches(lease(row), None));
    assert!(!agent_lease_matches(lease(empty), Some(held)));
    for column in 0..row.len() {
        for wrong in [
            LeaseColumn::Missing,
            LeaseColumn::Other,
            LeaseColumn::Text("other"),
            LeaseColumn::Signed(2),
        ] {
            let mut changed = row;
            changed[column] = wrong;
            assert!(!agent_lease_matches(lease(changed), Some(held)));
            let mut changed = empty;
            changed[column] = wrong;
            assert!(!agent_lease_matches(lease(changed), None));
        }
    }
}

#[test]
fn a_stored_shard_equals_the_bucket_in_either_width() {
    for accepted in [
        StoredShard::Missing,
        StoredShard::Narrow(37),
        StoredShard::Wide(37),
    ] {
        assert!(stored_shard_matches(accepted, 37));
    }
    for refused in [
        StoredShard::Narrow(38),
        StoredShard::Narrow(-37),
        StoredShard::Wide(65_536 + 37),
        StoredShard::Other,
    ] {
        assert!(!stored_shard_matches(refused, 37));
    }
}

const NO_REPAIRS: AgentRowRepairs = AgentRowRepairs {
    bind_first_message: |_, _| Ok(()),
    settle_purged_first_message: |_, _| Ok(()),
};

#[test]
fn a_purge_read_error_refuses_the_agent_after_identity_checks() {
    let agent = super::retained_decisions::agent();
    let mut row = agent_document(&agent).unwrap();
    let repairs = AgentRowRepairs {
        settle_purged_first_message: |_, _| Err(SandboxStoreError::Corrupt("purge receipt".into())),
        ..NO_REPAIRS
    };
    assert!(matches!(
        read_agent(&row, repairs),
        Err(SandboxStoreError::Corrupt(message)) if message == "purge receipt"
    ));
    row.insert("last_seq", -1_i64);
    assert!(matches!(
        read_agent(&row, repairs),
        Err(SandboxStoreError::Corrupt(message)) if message == "agent query fields disagree with its aggregate"
    ));
}

#[test]
fn every_query_column_group_must_match_the_decoded_agent() {
    let agent = super::retained_decisions::agent();
    let current = agent_document(&agent).unwrap();
    assert_eq!(read_agent(&current, NO_REPAIRS).unwrap(), agent);

    let mut historical = current.clone();
    historical.remove("shard_id");
    historical.remove("runtime_generation");
    assert_eq!(read_agent(&historical, NO_REPAIRS).unwrap(), agent);

    let shard = i64::from(current.get_i32("shard_id").unwrap());
    for (column, wrong) in [
        ("work_ready_at", Bson::String("stale".into())),
        ("shard_id", Bson::Int64(shard + 65_536)),
        ("status", Bson::String("paused".into())),
        ("work_lease_fence", Bson::Int64(3)),
        ("work_next_fence", Bson::Int64(-1)),
    ] {
        let mut changed = current.clone();
        changed.insert(column, wrong);
        assert!(
            matches!(read_agent(&changed, NO_REPAIRS), Err(SandboxStoreError::Corrupt(message))
                if message == "agent query fields disagree with its aggregate"),
            "{column}",
        );
    }
}

#[test]
fn agent_replacement_keeps_the_original_identity_sequence_and_schema() {
    use cma_core_store::agent_title_state::preserve_title_fields;
    use cma_core_store::sandbox_storage::agent_records::agent_replacement_fields;

    let agent = super::retained_decisions::agent();
    let mut expected = agent_document(&agent).unwrap();
    for retained in ["_id", "last_seq", "document_schema_version"] {
        assert!(expected.remove(retained).is_some());
    }
    preserve_title_fields(&mut expected);
    let replacement = agent_replacement_fields(&agent).unwrap();
    assert!(replacement.iter().eq(expected.iter()));
    assert_eq!(
        replacement.get_i64("revision").unwrap(),
        agent.revision as i64
    );
}

#[test]
fn only_the_runtime_generation_may_be_missing() {
    let agent = super::retained_decisions::agent();
    let original = agent_document(&agent).unwrap();
    assert_eq!(original.get("status"), Some(&Bson::String("ready".into())));
    assert_eq!(original.get("runtime_generation"), Some(&Bson::Int64(4)));
    assert_eq!(read_agent(&original, NO_REPAIRS).unwrap().id, agent.id);

    let mut older = original.clone();
    older.remove("runtime_generation");
    assert_eq!(read_agent(&older, NO_REPAIRS).unwrap().id, agent.id);

    for (field, wrong) in [
        ("status", None),
        ("status", Some(Bson::String("working".into()))),
        ("status", Some(Bson::Int64(4))),
        ("runtime_generation", Some(Bson::Int32(4))),
        ("runtime_generation", Some(Bson::Int64(5))),
        ("runtime_generation", Some(Bson::Null)),
        ("work_pending", None),
        (
            "work_pending",
            Some(Bson::Boolean(!original.get_bool("work_pending").unwrap())),
        ),
    ] {
        let mut changed = original.clone();
        match wrong {
            Some(value) => {
                changed.insert(field, value);
            }
            None => {
                changed.remove(field);
            }
        }
        assert!(
            matches!(read_agent(&changed, NO_REPAIRS), Err(SandboxStoreError::Corrupt(message))
            if message == "agent query fields disagree with its aggregate"),
            "{field}"
        );
    }

    for pending in [true, false] {
        let matches = |stored_pending, stored_generation| {
            agent_state_matches(
                Some(&"ready"),
                &"ready",
                stored_pending,
                pending,
                stored_generation,
                &"4",
                <&str>::eq,
            )
        };
        assert!(matches(Some(pending), Some(&"4")));
        assert!(!matches(Some(!pending), None));
        assert!(!matches(None, None));
    }
}

#[test]
fn an_invalid_turn_policy_is_refused_before_its_incarnation() {
    let mut agent = super::retained_decisions::agent();
    agent.conversation.turn_timeout = Some(
        TurnTimeout::admit(
            TurnTimeoutBinding {
                agent_id: agent.id.clone(),
                creation_key: agent.creation_key.clone(),
                creation_fingerprint: agent.creation_fingerprint.clone(),
                command_id: AgentCommandId("cmd_agent_reader".into()),
                turn_sequence: 1,
                operation_sequence: 1,
                runtime_generation: 4,
                runtime_boot: "a".repeat(32),
                conversation_id: "conversation".into(),
                prompt_id: layer3_adapter::PromptIdentity::new("conversation", 4, 1)
                    .as_str()
                    .into(),
            },
            "00000000-0000-0000-0000-000000000001".into(),
            TurnTimeoutCause::ServiceDeadline,
            10,
            20,
        )
        .unwrap(),
    );
    let document = agent_document(&agent).unwrap();
    assert_eq!(read_agent(&document, NO_REPAIRS).unwrap().id, agent.id);

    fn timeout_document(document: &mut mongodb::bson::Document) -> &mut mongodb::bson::Document {
        document
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("conversation")
            .unwrap()
            .get_document_mut("turn_timeout")
            .unwrap()
    }
    for (field, other) in [
        ("agent_id", "agt_foreign".to_string()),
        ("creation_key", "foreign-key".to_string()),
        ("creation_fingerprint", "f".repeat(64)),
    ] {
        let mut foreign = document.clone();
        timeout_document(&mut foreign)
            .get_document_mut("binding")
            .unwrap()
            .insert(field, other);
        assert!(
            matches!(
                read_agent(&foreign, NO_REPAIRS),
                Err(SandboxStoreError::Conflict)
            ),
            "{field}"
        );
        timeout_document(&mut foreign).insert("version", 2);
        assert!(
            matches!(read_agent(&foreign, NO_REPAIRS), Err(SandboxStoreError::Corrupt(message))
            if message == "invalid turn policy"),
            "{field}"
        );
    }

    let refused = turn_policy(
        &0,
        &3,
        |timeout| *timeout > 0,
        |_, _| panic!("the incarnation must not be read"),
    );
    assert_eq!(refused, Err(TurnPolicyRefusal::Invalid));
}

#[test]
fn a_new_agent_starts_at_revision_one_with_an_empty_log() {
    assert_eq!(agent_create(1, false, 0, 0), Ok(()));
    for (revision, resolved, live, last_seq) in [
        (0, false, 0, 0),
        (2, false, 0, 0),
        (1, true, 0, 0),
        (1, true, 0, 5),
        (1, false, 1, 0),
        (1, false, 2, 5),
    ] {
        assert_eq!(
            agent_create(revision, resolved, live, last_seq),
            Err(AgentCreateRefusal::Conflict)
        );
    }
    assert_eq!(
        agent_create(1, false, 0, 5),
        Err(AgentCreateRefusal::Sequence)
    );
}

#[test]
fn agent_columns_preserve_every_bson_type() {
    assert!(matches!(
        lease_column(&doc! {}, "lease"),
        LeaseColumn::Missing
    ));
    assert!(matches!(shard_column(None), StoredShard::Missing));
    for (kind, value) in super::bson_values::every_value() {
        let document = doc! { "lease": value.clone(), "shard_id": value };
        let lease = lease_column(&document, "lease");
        let shard = shard_column(document.get("shard_id"));
        match kind {
            "Null" => assert!(matches!(lease, LeaseColumn::Null)),
            "String" => assert!(matches!(lease, LeaseColumn::Text("1"))),
            "Int64" => assert!(matches!(lease, LeaseColumn::Signed(3))),
            _ => assert!(matches!(lease, LeaseColumn::Other), "lease: {kind}"),
        }
        match kind {
            "Int32" => assert!(matches!(shard, StoredShard::Narrow(2))),
            "Int64" => assert!(matches!(shard, StoredShard::Wide(3))),
            _ => assert!(matches!(shard, StoredShard::Other), "shard: {kind}"),
        }
    }
}
