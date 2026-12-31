use std::{sync::Arc, time::Duration};

use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
};
use tokio::time::Instant;

use super::{DispatchRouting, ShardRouter, ShardView};

fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://example.invalid".into(),
        expires_at_ms: 10_000,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 10,
    }
}

fn sample(
    started: Instant,
    sequence: u64,
    routing_generation: u64,
    members: Vec<Member>,
) -> MembershipUpdate {
    MembershipUpdate::Confirmed(ConfirmedMembership {
        sequence,
        routing_generation,
        membership: Membership { now_ms: 1, members },
        sample_started_at: started,
        valid_until: started + Duration::from_secs(8),
    })
}

/// Dispatch without a coordinator, for the tests of this program.
pub(crate) trait DispatchFixture: Sized {
    fn fixture() -> Self;

    /// Dispatch straight from a multi-member router without coordinator
    /// gating, so a test can publish placements that move buckets.
    fn fixture_router(local: &str) -> (Arc<ShardRouter>, Self);
}

impl DispatchFixture for DispatchRouting {
    fn fixture() -> Self {
        let now = Instant::now();
        let duration = Duration::from_secs(3_600);
        let mut local = member("fixture-member");
        local.expires_at_ms = duration.as_millis() as i64;
        let (router, dispatch) = Self::standalone(local.instance_id.clone());
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: 1,
                    routing_generation: 1,
                    membership: Membership {
                        now_ms: 0,
                        members: vec![local],
                    },
                    sample_started_at: now,
                    valid_until: now + duration,
                }),
                now,
            )
            .unwrap();
        dispatch
    }

    fn fixture_router(local: &str) -> (Arc<ShardRouter>, Self) {
        let router = Arc::new(ShardRouter::new(local.into()));
        (router.clone(), Self::from_publisher(router))
    }
}

mod mongo;
