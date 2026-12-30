verus! {
    pub open spec fn checkpoint_fields_rule(kind: PublicationKind, result: (Option<FieldWrite>, FieldWrite)) -> bool {
        result.1 == FieldWrite::Checkpoint
            && (result.0 == Some(FieldWrite::Lease) <==> kind == PublicationKind::Live)
            && (result.0.is_none() <==> kind == PublicationKind::Settlement)
    }

    pub open spec fn reopened_stream_rule(runtime: u64, expected: u64, matching_checkpoint: bool, result: bool) -> bool {
        !result <==> (runtime != expected || !matching_checkpoint)
    }
}
