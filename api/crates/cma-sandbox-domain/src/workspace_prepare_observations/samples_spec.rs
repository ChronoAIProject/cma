verus! {

pub open spec fn prepare_sample_rule(
    kept: Option<KeptSamples<'_>>, operation_id: &str, request_sha256: &str, terminal: bool, used: SampleUse,
) -> bool {
    match kept {
        None => used == SampleUse::First { terminal },
        Some(kept) => used == if terminal && !kept.has_terminal
            && kept.operation_id@ == operation_id@
            && kept.request_sha256@ == request_sha256@
        {
            SampleUse::Terminal
        } else {
            SampleUse::Drop
        },
    }
}

} // verus!
