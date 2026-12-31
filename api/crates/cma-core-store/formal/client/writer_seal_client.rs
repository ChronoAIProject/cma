use cma_core_store::agent_log_segments::writer_plan::{
    preflight::PublicationBinding,
    seal_fields::{fields, size_allowed, SealHead},
    SourceFormat,
};
use vstd::prelude::*;

verus! {
    fn seal_binds_current_head_and_source_tag() {
        proof {
            reveal_strlit("legacy_v1");
            reveal_strlit("segmented_v1");
            reveal_strlit("mongo");
        }
        let head = SealHead {
            binding: PublicationBinding { agent: "agent-a", incarnation: "inc-a", last_seq: 77 },
            ordinal: 3, first: 72, entries: 6, bytes: 211, lifetime_entries: 77, lifetime_bytes: 905,
        };
        let legacy = fields(head, SourceFormat::Legacy, "operation-a");
        let segmented = fields(head, SourceFormat::Segmented, "operation-b");
        assert(legacy.source_format@ == "legacy_v1"@ && segmented.source_format@ == "segmented_v1"@ && legacy.storage_kind@ == "mongo"@ && segmented.format_version == 1 && legacy.agent@ == "agent-a"@ && legacy.incarnation@ == "inc-a"@ && legacy.operation@ == "operation-a"@ && segmented.operation@ == "operation-b"@ && legacy.ordinal == 3 && legacy.start_seq == 72 && legacy.end_seq == 77 && legacy.entry_count == 6 && legacy.encoded_bytes == 211 && legacy.prefix_count == 77 && legacy.prefix_bytes == 905); // checks writer_seal_fields_rule with seal_binds_current_head_and_source_tag in writer_seal::seal_binds_current_head_and_source_tag
    }

    fn seal_bson_size_cap_is_inclusive() {
        let last = size_allowed(1_048_576);
        let too_large = size_allowed(1_048_577);
        assert(last && !too_large); // checks writer_seal_size_rule with seal_bson_size_cap_is_inclusive in writer_seal::seal_bson_size_cap_is_inclusive
    }
}
