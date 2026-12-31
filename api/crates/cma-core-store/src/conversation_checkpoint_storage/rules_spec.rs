verus! {
    pub open spec fn checkpoint_fields_rule(kind: PublicationKind, result: (Option<FieldWrite>, FieldWrite)) -> bool {
        result.1 == FieldWrite::Checkpoint
            && (result.0 == Some(FieldWrite::Lease) <==> kind == PublicationKind::Live)
            && (result.0.is_none() <==> kind == PublicationKind::Settlement)
    }

    pub open spec fn reopened_stream_rule(
        checkpoint: CheckpointAnchor, successor: SuccessorAnchor, target: u64, result: bool,
    ) -> bool {
        result <==> successor.conversation.is_some()
            && successor.conversation.unwrap()@ == checkpoint.conversation@
            && (successor.generation, successor.turn, successor.sequence)
                == (Some(target), checkpoint.turn, checkpoint.sequence)
            && checkpoint.generation == target
    }
}
