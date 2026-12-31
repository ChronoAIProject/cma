use cma_operation_runner::ownership::{
    confirmed_local_membership, drained_local_membership, legacy_local_membership,
    local_member_row, LegacyMemberReceipt, LocalMemberRow,
};
use cma_sandbox_domain::ownership::{Member, Membership, OwnershipError, PROTOCOL_VERSION};

fn member(instance_id: &str, expires_at_ms: i64, draining: bool, protocol: u32) -> Member {
    Member {
        instance_id: instance_id.into(),
        protocol,
        relay_address: String::new(),
        expires_at_ms,
        draining,
        owned_agents: 0,
        max_owned_agents: 1,
    }
}

#[test]
fn local_member_lookup_keeps_exact_indexes_and_duplicate_witnesses() {
    let mut sample = Membership {
        now_ms: 1000,
        members: vec![member("peer", 5000, false, PROTOCOL_VERSION)],
    };
    assert_eq!(local_member_row(&sample, "local"), LocalMemberRow::Missing);
    sample
        .members
        .push(member("local", 5000, false, PROTOCOL_VERSION));
    assert_eq!(
        local_member_row(&sample, "local"),
        LocalMemberRow::Exact {
            index: 1,
            member: &sample.members[1]
        }
    );
    sample
        .members
        .push(member("local-worker", 5000, false, PROTOCOL_VERSION));
    sample
        .members
        .push(member("local", 900, true, PROTOCOL_VERSION));
    sample
        .members
        .push(member("local", 6000, false, PROTOCOL_VERSION));
    assert_eq!(
        local_member_row(&sample, "local"),
        LocalMemberRow::Duplicate {
            first: 1,
            second: 3
        },
    );
}

#[test]
fn confirmed_local_membership_preserves_protocol_priority_and_exact_expiry() {
    let mut sample = Membership {
        now_ms: 1000,
        members: Vec::new(),
    };
    assert_eq!(
        confirmed_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::Stale)
    );
    let current = member("local", 1001, false, PROTOCOL_VERSION);
    sample.members.push(current.clone());
    assert_eq!(
        confirmed_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Ok(1001)
    );
    sample.members[0].expires_at_ms = 1000;
    assert_eq!(
        confirmed_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::Stale)
    );
    sample.members[0].protocol = PROTOCOL_VERSION + 1;
    sample.members[0].draining = true;
    assert!(sample.require_compatible().is_ok());
    assert_eq!(
        confirmed_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::IncompatibleProtocol)
    );
    sample.members[0].protocol = PROTOCOL_VERSION;
    sample.members.push(current);
    assert_eq!(
        confirmed_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::IncompatibleProtocol)
    );
}

#[test]
fn legacy_local_membership_preserves_diagnostics_and_expired_store_value() {
    let mut sample = Membership {
        now_ms: 1000,
        members: Vec::new(),
    };
    assert_eq!(
        legacy_local_membership(local_member_row(&sample, "local")),
        LegacyMemberReceipt::Missing
    );
    let expired = member("local", 950, false, PROTOCOL_VERSION);
    sample.members.push(expired.clone());
    assert_eq!(
        legacy_local_membership(local_member_row(&sample, "local")),
        LegacyMemberReceipt::Expiry(950)
    );
    sample.members[0].draining = true;
    assert_eq!(
        legacy_local_membership(local_member_row(&sample, "local")),
        LegacyMemberReceipt::Draining
    );
    sample.members.push(expired);
    assert_eq!(
        legacy_local_membership(local_member_row(&sample, "local")),
        LegacyMemberReceipt::Duplicate
    );
}

#[test]
fn drained_local_membership_needs_a_single_live_draining_row() {
    let mut sample = Membership {
        now_ms: 1000,
        members: Vec::new(),
    };
    assert_eq!(
        drained_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::Stale)
    );
    sample
        .members
        .push(member("local", 1001, false, PROTOCOL_VERSION));
    assert_eq!(
        drained_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::Stale)
    );
    sample.members[0].draining = true;
    assert_eq!(
        drained_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Ok(1001)
    );
    sample.members.push(sample.members[0].clone());
    assert_eq!(
        drained_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::Stale)
    );
    sample.members.pop();
    sample.members[0].expires_at_ms = 1000;
    assert_eq!(
        drained_local_membership(local_member_row(&sample, "local"), sample.now_ms),
        Err(OwnershipError::Stale)
    );
}
