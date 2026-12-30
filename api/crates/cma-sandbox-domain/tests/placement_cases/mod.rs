use cma_sandbox_domain::placement::{
    AgentPlacementTarget, DuePage, ScopedCandidate, ScopedCursor, WorkScope,
};
use cma_types::{AgentId, SandboxId};

#[test]
fn cursor_requires_the_exact_placement_revision() {
    for (current, cursor, expected) in [
        (0, 0, true),
        (42, 41, false),
        (42, 42, true),
        (42, 43, false),
        (u64::MAX, u64::MAX, true),
        (u64::MAX, 0, false),
        (0, u64::MAX, false),
    ] {
        let scope = WorkScope {
            member_instance_id: "",
            protocol: u32::MAX,
            buckets: &[],
            placement_revision: current,
        };
        let cursor = ScopedCursor {
            placement_revision: cursor,
            after: ("mixed key", AgentId("Agent A".into())),
        };
        assert_eq!(scope.accepts_cursor(&cursor), expected);
    }
}

#[test]
fn candidate_requires_revision_parent_shard_and_assignment() {
    type Case = (u64, &'static str, u16, &'static [u16], bool);
    let cases: &[Case] = &[
        (42, " A ", 382, &[0, 381, 382], true),
        (41, " A ", 382, &[0, 381, 382], false),
        (43, " A ", 382, &[0, 381, 382], false),
        (42, " A ", 381, &[0, 381, 382], false),
        (42, " A ", 382, &[0, 381, 383], false),
        (42, " A ", 382, &[], false),
        (42, " A ", 382, &[382, 382], true),
        (42, "A", 651, &[651], true),
        (42, "a", 579, &[579], true),
        (42, " a ", 476, &[476], true),
        (42, "hé", 75, &[75], true),
        (42, "", 0, &[0], true),
        (42, "fixture-1588", 1023, &[0, 1023], true),
        (42, "fixture-1588", 1024, &[0, 1024], false),
    ];
    for &(revision, parent, shard, buckets, expected) in cases {
        let scope = WorkScope {
            member_instance_id: "",
            protocol: u32::MAX,
            buckets,
            placement_revision: 42,
        };
        let candidate = ScopedCandidate {
            id: AgentId("unrelated agent".into()),
            sandbox_id: SandboxId(parent.into()),
            shard_id: shard,
            placement_revision: revision,
        };
        assert_eq!(
            scope.accepts(&candidate),
            expected,
            "revision {revision}, parent {parent:?}, shard {shard}, buckets {buckets:?}"
        );
    }
    let scope = WorkScope {
        member_instance_id: "",
        protocol: 7,
        buckets: &[382],
        placement_revision: 42,
    };
    assert!(scope.accepts_placement(42, 382, 382));
    assert!(!scope.accepts_placement(41, 382, 382));
    assert!(!scope.accepts_placement(42, 382, 381));
    assert!(!scope.accepts_placement(42, 381, 381));
}

#[test]
fn candidate_uses_binary_search_on_the_supplied_slice() {
    let buckets = [383, 382, 381];
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &buckets,
        placement_revision: u64::MAX,
    };
    let candidate = ScopedCandidate {
        id: 9,
        sandbox_id: SandboxId(" A ".into()),
        shard_id: 382,
        placement_revision: u64::MAX,
    };
    let historically_assigned = buckets.binary_search(&382).is_ok();
    assert_eq!(scope.accepts(&candidate), historically_assigned);
}

fn clone_eq<T: Clone + Eq>(value: &T) -> T {
    value.clone()
}

#[test]
fn placement_records_keep_their_fields_and_traits() {
    let target = AgentPlacementTarget {
        agent_id: AgentId(" Agent ".into()),
        sandbox_id: SandboxId(" Sandbox ".into()),
    };
    let target_clone = clone_eq(&target);
    assert_eq!(target_clone.agent_id.0, " Agent ");
    assert_eq!(target_clone.sandbox_id.0, " Sandbox ");
    assert_eq!(target, target_clone);
    assert_ne!(
        target,
        AgentPlacementTarget {
            agent_id: AgentId(" agent ".into()),
            ..clone_eq(&target)
        }
    );
    assert_ne!(
        target,
        AgentPlacementTarget {
            sandbox_id: SandboxId(" sandbox ".into()),
            ..clone_eq(&target)
        }
    );
    assert_eq!(
        format!("{target:?}"),
        r#"AgentPlacementTarget { agent_id: AgentId(" Agent "), sandbox_id: SandboxId(" Sandbox ") }"#
    );

    let first = ScopedCandidate {
        id: "first".to_owned(),
        sandbox_id: SandboxId(" A ".into()),
        shard_id: 382,
        placement_revision: 42,
    };
    let first_clone = clone_eq(&first);
    assert_eq!(first_clone.id, "first");
    assert_eq!(first_clone.sandbox_id.0, " A ");
    assert_eq!(first_clone.shard_id, 382);
    assert_eq!(first_clone.placement_revision, 42);
    assert_eq!(first, first_clone);
    for other in [
        ScopedCandidate {
            id: "other".to_owned(),
            ..clone_eq(&first)
        },
        ScopedCandidate {
            sandbox_id: SandboxId(" a ".into()),
            ..clone_eq(&first)
        },
        ScopedCandidate {
            shard_id: 381,
            ..clone_eq(&first)
        },
        ScopedCandidate {
            placement_revision: 43,
            ..clone_eq(&first)
        },
    ] {
        assert_ne!(first, other);
    }
    assert_eq!(
        format!("{first:?}"),
        r#"ScopedCandidate { id: "first", sandbox_id: SandboxId(" A "), shard_id: 382, placement_revision: 42 }"#
    );

    let cursor = ScopedCursor {
        placement_revision: 42,
        after: "last".to_owned(),
    };
    fn require_eq<T: Eq>(_: &T) {}
    require_eq(&cursor);
    let cursor_cases = [(42, "last", true), (43, "last", false), (42, "LAST", false)];
    for (revision, key, expected) in cursor_cases {
        assert_eq!(
            cursor
                == ScopedCursor {
                    placement_revision: revision,
                    after: key.to_owned(),
                },
            expected
        );
    }
    assert_eq!(
        format!("{cursor:?}"),
        r#"ScopedCursor { placement_revision: 42, after: "last" }"#
    );

    let scope = WorkScope {
        member_instance_id: " Member ",
        protocol: 17,
        buckets: &[0, 382, 1023],
        placement_revision: 42,
    };
    assert_eq!(
        format!("{scope:?}"),
        r#"WorkScope { member_instance_id: " Member ", protocol: 17, buckets: [0, 382, 1023], placement_revision: 42 }"#
    );
    let page = DuePage {
        candidates: vec![
            first.clone(),
            ScopedCandidate {
                id: "last".to_owned(),
                ..first
            },
        ],
        next: Some(cursor),
    };
    assert_eq!(page.candidates[0].id, "first");
    assert_eq!(page.candidates[1].id, "last");
    assert_eq!(page.next.unwrap().after, "last");
    let empty = DuePage::<(), ()> {
        candidates: vec![],
        next: None,
    };
    assert!(empty.candidates.is_empty());
    assert!(empty.next.is_none());
}
