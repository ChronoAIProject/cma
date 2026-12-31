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
        assert((result.0 == Some(FieldWrite::Lease)) <==> (kind == PublicationKind::Live));
        assert(result.0.is_none() <==> kind == PublicationKind::Settlement);
    }

    fn generation(checkpoint: CheckpointAnchor<'_>, successor: SuccessorAnchor<'_>, target: u64) {
        let stored = CheckpointAnchor {
            conversation: "conversation",
            generation: 8,
            turn: Some(5),
            sequence: 12,
        };
        let current = SuccessorAnchor {
            conversation: Some("conversation"),
            generation: Some(8),
            turn: Some(5),
            sequence: 12,
        };
        let changed = may_reopen(stored, current, 7);
        assert(!changed); // checks reopened_stream_rule with conversation_checkpoint_storage_client::generation in conversation_checkpoint_storage::stream_carry_requires_matching_validated_generation
        let exact = may_reopen(stored, current, 8);
        assert(exact);
        let allowed = may_reopen(checkpoint, successor, target);
        if allowed {
            assert(checkpoint.generation == target && successor.generation == Some(target));
            assert(successor.turn == checkpoint.turn && successor.sequence == checkpoint.sequence);
            assert(successor.conversation.is_some());
            assert(successor.conversation.unwrap()@ == checkpoint.conversation@);
        }
    }
}
