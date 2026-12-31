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

#[test]
fn only_the_runtime_generation_may_be_missing() {
    for pending in [true, false] {
        assert!(agent_state_matches(
            true,
            pending,
            Some(pending),
            Some(true)
        ));
        assert!(agent_state_matches(true, pending, Some(pending), None));
        assert!(!agent_state_matches(
            true,
            pending,
            Some(pending),
            Some(false)
        ));
        assert!(!agent_state_matches(true, pending, Some(!pending), None));
        assert!(!agent_state_matches(true, pending, None, None));
        assert!(!agent_state_matches(false, pending, Some(pending), None));
    }
}

#[test]
fn an_invalid_turn_policy_is_refused_before_its_incarnation() {
    assert_eq!(turn_policy(true, || true), Ok(()));
    assert_eq!(
        turn_policy(true, || false),
        Err(TurnPolicyRefusal::OtherIncarnation)
    );
    let refused = turn_policy(false, || panic!("the incarnation must not be read"));
    assert_eq!(refused, Err(TurnPolicyRefusal::Invalid));
}

#[test]
fn a_new_agent_starts_at_revision_one_with_an_empty_log() {
    assert_eq!(agent_create(1, false, 0), Ok(()));
    for (revision, has_skills, last_seq) in
        [(0, false, 0), (2, false, 0), (1, true, 0), (1, true, 5)]
    {
        assert_eq!(
            agent_create(revision, has_skills, last_seq),
            Err(AgentCreateRefusal::Conflict)
        );
    }
    assert_eq!(agent_create(1, false, 5), Err(AgentCreateRefusal::Sequence));
}
