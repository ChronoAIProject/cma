use std::cell::Cell;

use layer2_core::{
    agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope},
    SandboxId,
};

#[test]
fn placement_predicates_compare_the_entire_revision() {
    // Each mismatched pair has identical low 32 bits.
    for (current, observed, expected) in [
        (42, 4_294_967_338, false),
        (4_294_967_338, 42, false),
        (4_294_967_338, 4_294_967_338, true),
    ] {
        let scope = WorkScope {
            member_instance_id: "member",
            protocol: 1,
            buckets: &[382],
            placement_revision: current,
        };
        let cursor = ScopedCursor {
            placement_revision: observed,
            after: 17,
        };
        let candidate = ScopedCandidate {
            id: 23,
            sandbox_id: SandboxId(" A ".into()),
            shard_id: 382,
            placement_revision: observed,
        };
        assert_eq!(scope.accepts_cursor(&cursor), expected);
        assert_eq!(scope.accepts(&candidate), expected);
    }
}

#[test]
fn an_assigned_shard_cannot_alias_the_canonical_parent_shard() {
    let scope = WorkScope {
        member_instance_id: "member",
        protocol: 1,
        buckets: &[382, 638, 1406],
        placement_revision: 42,
    };
    // The latter two records share the canonical shard's low 8 and 10
    // bits respectively, but each names a different bucket.
    for (shard, expected) in [(382, true), (638, false), (1406, false)] {
        let candidate = ScopedCandidate {
            id: 17,
            sandbox_id: SandboxId(" A ".into()),
            shard_id: shard,
            placement_revision: 42,
        };
        assert_eq!(scope.accepts(&candidate), expected);
    }
}

#[test]
fn scope_accepts_borrowed_payloads_without_trait_bounds() {
    struct Opaque<'a>(&'a Cell<u8>);

    let candidate_payload = Cell::new(13);
    let cursor_payload = Cell::new(29);
    let member = String::from("member");
    let buckets = [382];
    let scope = WorkScope {
        member_instance_id: &member,
        protocol: 1,
        buckets: &buckets,
        placement_revision: 42,
    };
    let page = DuePage {
        candidates: vec![ScopedCandidate {
            id: Opaque(&candidate_payload),
            sandbox_id: SandboxId(" A ".into()),
            shard_id: 382,
            placement_revision: 42,
        }],
        next: Some(ScopedCursor {
            placement_revision: 42,
            after: Opaque(&cursor_payload),
        }),
    };
    let candidate = &page.candidates[0];
    let cursor = page.next.as_ref().unwrap();
    assert!(scope.accepts(candidate));
    assert!(scope.accepts_cursor(cursor));
    assert_eq!(candidate.id.0.get(), 13);
    assert_eq!(cursor.after.0.get(), 29);
}

#[test]
fn placement_record_traits_keep_their_independent_payload_bounds() {
    #[derive(Clone)]
    struct CloneOnly(u8);

    let candidate = ScopedCandidate {
        id: CloneOnly(71),
        sandbox_id: SandboxId(" A ".into()),
        shard_id: 382,
        placement_revision: 42,
    };
    let cloned = Clone::clone(&candidate);
    assert_eq!(cloned.id.0, 71);
    assert_eq!(cloned.sandbox_id.0, " A ");
    assert_eq!(cloned.shard_id, 382);
    assert_eq!(cloned.placement_revision, 42);

    let candidate = |id| ScopedCandidate {
        id,
        sandbox_id: SandboxId(" A ".into()),
        shard_id: 382,
        placement_revision: 42,
    };
    let cursor = |after| ScopedCursor {
        placement_revision: 42,
        after,
    };
    assert_eq!(candidate(1.25_f32), candidate(1.25_f32));
    assert_ne!(candidate(1.25_f32), candidate(2.5_f32));
    assert_ne!(candidate(f32::NAN), candidate(f32::NAN));
    assert_eq!(cursor(1.25_f32), cursor(1.25_f32));
    assert_ne!(cursor(1.25_f32), cursor(2.5_f32));
    assert_ne!(cursor(f32::NAN), cursor(f32::NAN));
}
