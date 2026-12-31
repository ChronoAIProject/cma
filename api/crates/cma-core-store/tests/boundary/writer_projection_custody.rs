use cma_core_store::agent_log_segments::{
    writer_plan::SourceFormat,
    writer_projection::custody::{progresses, starts, ProjectionHead},
};

#[test]
fn projection_revision_and_agent_custody_are_source_specific() {
    let agents = ("agt_a", "agt_a", "agt_a");
    assert!(starts(SourceFormat::Legacy, 0, (70, 1), agents));
    assert!(!starts(SourceFormat::Legacy, 1, (70, 1), agents));
    assert!(starts(SourceFormat::Segmented, 4, (70, 71), agents));
    assert!(!starts(
        SourceFormat::Segmented,
        4,
        (i64::MAX, i64::MIN),
        agents,
    ));
    assert!(!starts(
        SourceFormat::Segmented,
        4,
        (70, 71),
        ("agt_a", "agt_a", "agt_b"),
    ));
}

#[test]
fn projection_progress_preserves_lineage_and_unsigned_sequence() {
    let head = |last_seq, evidence_generation| ProjectionHead {
        agent: "agt_a",
        incarnation: "current",
        evidence_generation,
        last_seq,
    };
    assert!(progresses(
        head(10, "g1"),
        head(74, "g1"),
        "current",
        (10, 74),
        64,
    ));
    assert!(!progresses(
        head(10, "g1"),
        head(74, "g2"),
        "current",
        (10, 74),
        64,
    ));
    assert!(!progresses(
        head(10, "g1"),
        head(75, "g1"),
        "current",
        (10, 75),
        65,
    ));
    assert!(!progresses(
        head(-1, "g1"),
        head(-1, "g1"),
        "current",
        (u64::MAX, u64::MAX),
        0,
    ));
    assert!(progresses(
        head(74, "g1"),
        head(74, "g1"),
        "current",
        (74, 74),
        0,
    ));
}
