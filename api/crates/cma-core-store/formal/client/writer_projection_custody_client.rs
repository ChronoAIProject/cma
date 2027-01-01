use cma_core_store::agent_log_segments::{
    writer_plan::SourceFormat,
    writer_projection::custody::{progresses, starts, ProjectionHead},
};
use vstd::prelude::*;

verus! {
    fn projection_revision_and_agent_custody_are_source_specific() {
        let legacy = starts(SourceFormat::Legacy, 0, (70, 1), ("agt_a", "agt_a", "agt_a"));
        let wrong_ordinal = starts(SourceFormat::Legacy, 1, (70, 1), ("agt_a", "agt_a", "agt_a"));
        let segmented = starts(SourceFormat::Segmented, 4, (70, 71), ("agt_a", "agt_a", "agt_a"));
        let overflow = starts(SourceFormat::Segmented, 4, (i64::MAX, i64::MIN), ("agt_a", "agt_a", "agt_a"));
        let foreign = starts(SourceFormat::Segmented, 4, (70, 71), ("agt_a", "agt_a", "agt_b"));
        assert(legacy && !wrong_ordinal && segmented && !overflow && !foreign); // checks writer_projection_start_rule with projection_revision_and_agent_custody_are_source_specific in writer_projection_custody::projection_revision_and_agent_custody_are_source_specific
    }

    fn projection_progress_preserves_lineage_and_unsigned_sequence() {
        let before = ProjectionHead { agent: "agt_a", incarnation: "current", evidence_generation: "g1", last_seq: 10 };
        let after = ProjectionHead { agent: "agt_a", incarnation: "current", evidence_generation: "g1", last_seq: 74 };
        let accepted = progresses(before, after, "current", (10, 74), 64);
        let before = ProjectionHead { agent: "agt_a", incarnation: "current", evidence_generation: "g1", last_seq: 10 };
        let after = ProjectionHead { agent: "agt_a", incarnation: "current", evidence_generation: "g2", last_seq: 74 };
        let foreign = progresses(before, after, "current", (10, 74), 64);
        assert(accepted && !foreign); // checks writer_projection_progress_rule with projection_progress_preserves_lineage_and_unsigned_sequence in writer_projection_custody::projection_progress_preserves_lineage_and_unsigned_sequence
        let before = ProjectionHead { agent: "agt_a", incarnation: "current", evidence_generation: "g1", last_seq: -1 };
        let after = ProjectionHead { agent: "agt_a", incarnation: "current", evidence_generation: "g1", last_seq: -1 };
        let wrapped = progresses(before, after, "current", (u64::MAX, u64::MAX), 0);
        assert(!wrapped);
    }
}
