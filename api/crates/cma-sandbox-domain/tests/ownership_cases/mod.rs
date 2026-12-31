use cma_sandbox_domain::ownership::{Member, Membership, OwnershipError};

fn member() -> Member {
    Member {
        instance_id: "member-a".into(),
        protocol: 1,
        relay_address: "http://example.invalid".into(),
        expires_at_ms: 21,
        draining: false,
        owned_agents: 3,
        max_owned_agents: 4,
    }
}

#[test]
fn member_liveness_ends_at_expiry() {
    let member = member();
    assert!(member.is_live(20));
    assert!(!member.is_live(21));
    assert!(!member.is_live(22));
}

#[test]
fn claim_requires_live_compatible_spare_capacity_and_no_drain() {
    assert!(member().can_claim(20));
    assert!(!member().can_claim(21));
    for denied in [
        Member {
            draining: true,
            ..member()
        },
        Member {
            protocol: 2,
            ..member()
        },
        Member {
            owned_agents: 4,
            ..member()
        },
    ] {
        assert!(!denied.can_claim(20));
    }
}

#[test]
fn a_live_incompatible_member_refuses_the_whole_sample() {
    let incompatible = Member {
        protocol: 2,
        draining: true,
        ..member()
    };
    let live = Membership {
        now_ms: 20,
        members: vec![member(), incompatible.clone()],
    };
    assert_eq!(
        live.require_compatible(),
        Err(OwnershipError::IncompatibleProtocol)
    );
    let expired = Membership {
        now_ms: 21,
        members: vec![incompatible],
    };
    assert_eq!(expired.require_compatible(), Ok(()));
}

#[test]
fn membership_record_and_refusal_keep_their_literal_formats() {
    let row = r#"{"instance_id":"member-a","protocol":1,"relay_address":"http://example.invalid","expires_at_ms":21,"draining":false,"owned_agents":3,"max_owned_agents":4}"#;
    assert_eq!(serde_json::to_string(&member()).unwrap(), row);
    assert_eq!(serde_json::from_str::<Member>(row).unwrap(), member());
    assert_eq!(
        OwnershipError::IncompatibleProtocol.to_string(),
        "Agent Manager ownership protocol is incompatible",
    );
}
