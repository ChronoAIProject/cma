use cma_core_store::conversation_checkpoint_storage::rules::*;
use vstd::prelude::*;

verus! {
    fn write_fields(kind: PublicationKind) {
        let live = fields(PublicationKind::Live);
        assert(live == (Some(FieldWrite::Lease), FieldWrite::Checkpoint)); // checks checkpoint_fields_rule with conversation_checkpoint_storage_client::write_fields in conversation_checkpoint_storage::live_publication_installs_the_lease_before_the_checkpoint
        let settlement = fields(PublicationKind::Settlement);
        assert(settlement.0.is_none() && settlement.1 == FieldWrite::Checkpoint);
        let result = fields(kind);
        assert(result.1 == FieldWrite::Checkpoint);
    }

    fn generation(runtime: u64, expected: u64, matches: bool) {
        let changed = may_reopen(7, 8, true);
        assert(!changed); // checks reopened_stream_rule with conversation_checkpoint_storage_client::generation in conversation_checkpoint_storage::stream_carry_requires_matching_validated_generation
        let exact = may_reopen(8, 8, true);
        assert(exact);
        if may_reopen(runtime, expected, matches) { assert(runtime == expected && matches); }
    }
}
