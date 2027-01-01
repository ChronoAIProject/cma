use cma_core_store::agent_log_segments::writer_plan::{
    preflight::PublicationBinding,
    seal_fields::{fields, size_allowed, SealHead},
    SourceFormat,
};

#[test]
fn seal_binds_current_head_and_source_tag() {
    let head = SealHead {
        binding: PublicationBinding {
            agent: "agent-a",
            incarnation: "inc-a",
            last_seq: 77,
        },
        ordinal: 3,
        first: 72,
        entries: 6,
        bytes: 211,
        lifetime_entries: 77,
        lifetime_bytes: 905,
    };
    let legacy = fields(head, SourceFormat::Legacy, "operation-a");
    let segmented = fields(head, SourceFormat::Segmented, "operation-b");
    assert_eq!(legacy.source_format, "legacy_v1");
    assert_eq!(segmented.source_format, "segmented_v1");
    for (seal, operation) in [(legacy, "operation-a"), (segmented, "operation-b")] {
        assert_eq!(
            (seal.agent, seal.incarnation, seal.operation),
            ("agent-a", "inc-a", operation)
        );
        assert_eq!(
            (seal.format_version, seal.storage_kind, seal.ordinal),
            (1, "mongo", 3)
        );
        assert_eq!(
            (
                seal.start_seq,
                seal.end_seq,
                seal.entry_count,
                seal.encoded_bytes
            ),
            (72, 77, 6, 211)
        );
        assert_eq!((seal.prefix_count, seal.prefix_bytes), (77, 905));
    }
}

#[test]
fn seal_bson_size_cap_is_inclusive() {
    assert!(size_allowed(1_048_576));
    assert!(!size_allowed(1_048_577));
}
