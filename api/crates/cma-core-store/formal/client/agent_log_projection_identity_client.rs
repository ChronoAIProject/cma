use cma_core_store::agent_log_segments::projection::identity::{
    plan_projection_read, ProjectionHead, ProjectionRead, StoredProjection,
};
use vstd::prelude::*;

verus! {

fn projection_observes_matching_source_even_when_the_record_is_inconsistent() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("other");
        reveal_strlit("incarnation");
        reveal_strlit("generation");
    }
    let head = ProjectionHead { agent: "agent", incarnation: "incarnation",
        evidence_generation: "generation", last: 7, revision: 4 };
    let old_revision = StoredProjection {
        head: ProjectionHead { agent: "agent", incarnation: "incarnation",
            evidence_generation: "generation", last: 7, revision: 3 },
        format: 1,
        record_through: 7,
    };
    let wrong_position = StoredProjection {
        head: ProjectionHead { agent: "agent", incarnation: "incarnation",
            evidence_generation: "generation", last: 6, revision: 4 },
        format: 1,
        record_through: 6,
    };
    let foreign_source = StoredProjection {
        head: ProjectionHead { agent: "other", incarnation: "incarnation",
            evidence_generation: "generation", last: 7, revision: 4 },
        format: 1,
        record_through: 7,
    };
    let exact_row = StoredProjection {
        head: ProjectionHead { agent: "agent", incarnation: "incarnation",
            evidence_generation: "generation", last: 7, revision: 4 },
        format: 1,
        record_through: 7,
    };
    let stale = plan_projection_read(head, old_revision);
    let head = ProjectionHead { agent: "agent", incarnation: "incarnation",
        evidence_generation: "generation", last: 7, revision: 4 };
    let wrong = plan_projection_read(head, wrong_position);
    let head = ProjectionHead { agent: "agent", incarnation: "incarnation",
        evidence_generation: "generation", last: 7, revision: 4 };
    let foreign = plan_projection_read(head, foreign_source);
    let head = ProjectionHead { agent: "agent", incarnation: "incarnation",
        evidence_generation: "generation", last: 7, revision: 4 };
    let current = plan_projection_read(head, exact_row);
    assert((stale matches ProjectionRead::Inconsistent { through: 7, expected: 7 }) // checks projection_read_identity_rule with projection_observes_matching_source_even_when_the_record_is_inconsistent in agent_log_projection_identity::projection_observation_precedes_exact_identity_and_aggregate_refusal
        && (wrong matches ProjectionRead::Inconsistent { through: 6, expected: 7 })
        && foreign is Foreign
        && (current matches ProjectionRead::Current { through: 7, expected: 7 }));
}

}
