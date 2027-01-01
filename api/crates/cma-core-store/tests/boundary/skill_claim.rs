use cma_core_store::{
    agent_worker_store::skill_claim::rules::*, work_publication::rules::FenceFailure,
};
use cma_kit_mongo::transactions::CommitResolution;

type Leave = ClaimLeave<&'static str, i32>;

#[test]
fn only_a_member_of_this_process_reads_due_skills() {
    let member = ClaimMember {
        protocol: 2,
        member: "member",
        blank: false,
        local: Some("member"),
    };
    let accepted = |asks| member_accepted(&asks, 2, "unclaimed");
    for (asks, expected) in [
        (member, true),
        (
            ClaimMember {
                local: None,
                ..member
            },
            true,
        ),
        (
            ClaimMember {
                local: Some("other"),
                ..member
            },
            false,
        ),
        (
            ClaimMember {
                protocol: 3,
                ..member
            },
            false,
        ),
        (
            ClaimMember {
                blank: true,
                ..member
            },
            false,
        ),
        (
            ClaimMember {
                member: "unclaimed",
                local: None,
                ..member
            },
            false,
        ),
    ] {
        assert_eq!(accepted(asks), expected, "{asks:?}");
    }
    // The size of the page is refused before the member is looked at.
    for (limit, accepted, buckets, expected) in [
        (0, false, 0, DueRead::InvalidPage),
        (101, true, 1, DueRead::InvalidPage),
        (100, false, 1, DueRead::Nothing),
        (100, true, 0, DueRead::Nothing),
        (1, true, 1, DueRead::Rows),
        (100, true, 1, DueRead::Rows),
    ] {
        assert_eq!(due_read(limit, 100, accepted, buckets), expected);
    }
}

#[test]
fn a_due_row_stands_in_the_shard_of_its_sandbox() {
    assert_eq!([0, 1, 2].map(lease_must_read), [false, false, true]);
    let row = DueRow {
        agent: b"agent",
        sandbox: b"sandbox",
        stored_shard: StoredShard::Int32(7),
        shard: 7,
        served: true,
        lease: None,
    };
    for (row, expected) in [
        (row, true),
        (
            DueRow {
                stored_shard: StoredShard::Int64(7),
                ..row
            },
            true,
        ),
        (
            DueRow {
                lease: Some(true),
                ..row
            },
            true,
        ),
        (
            DueRow {
                lease: Some(false),
                ..row
            },
            false,
        ),
        (
            DueRow {
                stored_shard: StoredShard::Int32(8),
                ..row
            },
            false,
        ),
        (
            DueRow {
                stored_shard: StoredShard::Int64(8),
                ..row
            },
            false,
        ),
        (
            DueRow {
                stored_shard: StoredShard::Int64(65_543),
                ..row
            },
            false,
        ),
        (
            DueRow {
                stored_shard: StoredShard::Int32(-65_529),
                ..row
            },
            false,
        ),
        (
            DueRow {
                stored_shard: StoredShard::Other,
                ..row
            },
            false,
        ),
        (
            DueRow {
                served: false,
                ..row
            },
            false,
        ),
        (DueRow { agent: b"", ..row }, false),
        (
            DueRow {
                sandbox: b"",
                ..row
            },
            false,
        ),
    ] {
        assert_eq!(due_row(&row), expected, "{row:?}");
    }
    assert_eq!(
        [0, 1, 2].map(|found| page_full(found, 2)),
        [false, false, true]
    );
}

#[test]
fn each_stored_type_is_read_as_its_shard() {
    let read = |value: Option<&mongodb::bson::Bson>| StoredShard::from(value);
    assert_eq!(read(None), StoredShard::Other);
    for (name, value) in super::bson_values::every_value() {
        let expected = match name {
            "Int32" => StoredShard::Int32(2),
            "Int64" => StoredShard::Int64(3),
            _ => StoredShard::Other,
        };
        assert_eq!(read(Some(&value)), expected, "{name}");
    }
}

#[test]
fn a_claim_writes_under_its_own_authority() {
    assert!(claim_starts(true, true, 1));
    for (accepted, in_scope, seconds) in [(false, true, 1), (true, false, 1), (true, true, 0)] {
        assert!(!claim_starts(accepted, in_scope, seconds));
    }
    let held = HeldAuthority {
        current: true,
        member: "member",
        protocol: 2,
        agent: "agent",
        placed: Some(("agent", "sandbox")),
    };
    for (held, expected) in [
        (held, true),
        (
            HeldAuthority {
                current: false,
                ..held
            },
            false,
        ),
        (
            HeldAuthority {
                member: "other",
                ..held
            },
            false,
        ),
        (
            HeldAuthority {
                protocol: 3,
                ..held
            },
            false,
        ),
        (
            HeldAuthority {
                agent: "other",
                ..held
            },
            false,
        ),
        (
            HeldAuthority {
                placed: None,
                ..held
            },
            false,
        ),
        (
            HeldAuthority {
                placed: Some(("other", "sandbox")),
                ..held
            },
            false,
        ),
        (
            HeldAuthority {
                placed: Some(("agent", "other")),
                ..held
            },
            false,
        ),
    ] {
        assert_eq!(
            authority_covers(&held, "member", 2, "agent", "sandbox"),
            expected,
            "{held:?}"
        );
    }
    assert_eq!(claim_owner(false, None), ClaimOwner::Unowned);
    assert_eq!(claim_owner(false, Some(3)), ClaimOwner::Unowned);
    assert_eq!(claim_owner(true, None), ClaimOwner::Refused);
    assert_eq!(claim_owner(true, Some(3)), ClaimOwner::Epoch(3));
}

#[test]
fn a_claim_lasts_its_whole_lease() {
    let candidate = ("agent", "sandbox");
    assert!(still_due(candidate, candidate, false, true));
    for (read, leased, due) in [
        (("other", "sandbox"), false, true),
        (("agent", "other"), false, true),
        (candidate, true, true),
        (candidate, false, false),
    ] {
        assert!(!still_due(read, candidate, leased, due));
    }
    // The old conversion and sum, at their limits.
    for (server, lease) in [
        (1_000, 500),
        (i64::MAX, 0),
        (i64::MAX, 1),
        (-1, i64::MAX as u128),
        (-1, i64::MAX as u128 + 1),
        (i64::MIN, u128::MAX),
    ] {
        let old = i64::try_from(lease)
            .ok()
            .and_then(|lease| server.checked_add(lease));
        assert_eq!(claim_expiry(server, lease), old);
    }
}

#[test]
fn only_a_confirmed_commit_returns_the_skill() {
    let transient = |code: &i32| *code == 112;
    let step = |outcome| -> Result<&str, Leave> {
        claim_step(outcome, |refusal| *refusal == "conflict", transient)
    };
    for (outcome, expected) in [
        (Ok(Some("claimed")), Ok("claimed")),
        (Ok(None), Err(Leave::Unclaimed)),
        (Err(FenceFailure::Domain("conflict")), Err(Leave::Unclaimed)),
        (
            Err(FenceFailure::Domain("corrupt")),
            Err(Leave::Refused("corrupt")),
        ),
        (Err(FenceFailure::Driver(112)), Err(Leave::Again)),
        (Err(FenceFailure::Driver(9)), Err(Leave::Failed(9))),
    ] {
        assert_eq!(step(outcome), expected);
    }
    assert_eq!(driver_leave::<&str, _, _>(112, transient), Leave::Again);
    assert_eq!(driver_leave::<&str, _, _>(9, transient), Leave::Failed(9));
    for (reply, expected) in [
        (ClaimReply::Committed, ClaimEnd::Claimed("claimed")),
        (ClaimReply::Retry, ClaimEnd::Again),
        (ClaimReply::Failed(9), ClaimEnd::Failed(9)),
        (ClaimReply::Unknown(9), ClaimEnd::Failed(9)),
    ] {
        assert_eq!(claim_end("claimed", reply), expected);
    }
}

#[test]
fn every_end_of_an_attempt_has_its_answer() {
    for (resolution, expected) in [
        (CommitResolution::Committed, ClaimReply::Committed),
        (CommitResolution::Retry(1), ClaimReply::Retry),
        (CommitResolution::Failed(2), ClaimReply::Failed(2)),
        (CommitResolution::Unknown(3), ClaimReply::Unknown(3)),
    ] {
        assert_eq!(claim_reply(resolution), expected);
    }
    assert_eq!([0, 1, 7].map(claim_fence), [None, Some(1), Some(7)]);

    type Answer = Result<Option<Option<&'static str>>, &'static str>;
    let convert = |code: i32| if code == 9 { "converted" } else { "other" };
    let left: [(Leave, Answer); 4] = [
        (Leave::Again, Ok(None)),
        (Leave::Unclaimed, Ok(Some(None))),
        (Leave::Refused("corrupt"), Err("corrupt")),
        (Leave::Failed(9), Err("converted")),
    ];
    for (leave, expected) in left {
        assert_eq!(attempt_left(leave, convert), expected);
    }
    let ended: [(ClaimEnd<&'static str, i32>, Answer); 3] = [
        (ClaimEnd::Claimed("claimed"), Ok(Some(Some("claimed")))),
        (ClaimEnd::Again, Ok(None)),
        (ClaimEnd::Failed(9), Err("converted")),
    ];
    for (end, expected) in ended {
        assert_eq!(attempt_ended(end, convert), expected);
    }
}
