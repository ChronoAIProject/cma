use cma_sandbox_domain::placement as domain;
use layer2_core::{
    agent_ownership::{self, placement},
    AgentId, SandboxId,
};

fn same<T>(_: T, _: T) {}

#[test]
fn ownership_paths_accept_the_same_typed_work_and_cursor() {
    same(
        agent_ownership::WorkScope::accepts::<AgentId>,
        placement::WorkScope::accepts::<AgentId>,
    );
    same(
        placement::WorkScope::accepts::<AgentId>,
        domain::WorkScope::accepts::<AgentId>,
    );
    same(
        agent_ownership::WorkScope::accepts_cursor::<(String, AgentId)>,
        placement::WorkScope::accepts_cursor::<(String, AgentId)>,
    );
    same(
        placement::WorkScope::accepts_cursor::<(String, AgentId)>,
        domain::WorkScope::accepts_cursor::<(String, AgentId)>,
    );
    let _: Option<&dyn agent_ownership::ParentPlacement> = None::<&dyn placement::ParentPlacement>;
    let _: Option<&dyn placement::ParentPlacement> = None::<&dyn domain::ParentPlacement>;

    let target: agent_ownership::AgentPlacementTarget = placement::AgentPlacementTarget {
        agent_id: AgentId("agent".into()),
        sandbox_id: SandboxId(" A ".into()),
    };
    let target: domain::AgentPlacementTarget = target;
    let buckets = [0, 381, 382, 1023];
    let scope: agent_ownership::WorkScope<'_> = placement::WorkScope {
        member_instance_id: "fixture-member",
        protocol: u32::MAX,
        buckets: &buckets,
        placement_revision: u64::MAX,
    };
    let scope: domain::WorkScope<'_> = scope;
    let candidate: agent_ownership::ScopedCandidate<AgentId> = placement::ScopedCandidate {
        id: target.agent_id,
        sandbox_id: target.sandbox_id,
        shard_id: 382,
        placement_revision: u64::MAX,
    };
    let candidate: domain::ScopedCandidate<AgentId> = candidate;
    let cursor: agent_ownership::ScopedCursor<_> = placement::ScopedCursor {
        placement_revision: u64::MAX,
        after: ("last".to_owned(), candidate.id.clone()),
    };
    let cursor: domain::ScopedCursor<_> = cursor;
    assert!(scope.accepts(&candidate));
    assert!(scope.accepts_cursor(&cursor));
    assert!(!scope.accepts(&placement::ScopedCandidate {
        placement_revision: 0,
        ..candidate.clone()
    }));
    assert!(!scope.accepts(&placement::ScopedCandidate {
        shard_id: 381,
        ..candidate.clone()
    }));
    let other_buckets = placement::WorkScope {
        buckets: &[381, 383],
        ..scope
    };
    assert!(!other_buckets.accepts(&candidate));
    assert!(!scope.accepts_cursor(&placement::ScopedCursor {
        placement_revision: u64::MAX - 1,
        after: cursor.after.clone(),
    }));
    let page: agent_ownership::DuePage<_, _> = placement::DuePage {
        candidates: vec![candidate.clone()],
        next: Some(cursor),
    };
    let page: domain::DuePage<_, _> = page;
    assert_eq!(page.candidates, vec![candidate]);
    assert_eq!(
        page.next.unwrap().after,
        ("last".into(), AgentId("agent".into()))
    );
}
