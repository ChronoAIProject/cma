verus! {

pub open spec fn startup_interruption_rule(
    interruption: &MemoryStartupInterruption, observed_fence: u64, last_seq: u64,
    lease: Option<(u64, &str, MajorOpKind)>, result: bool,
) -> bool {
    let valid_custody = match lease {
        Some((fence, id, kind)) if fence == interruption.fence =>
            id@ == interruption.operation_id@ && kind == interruption.kind,
        _ => true,
    };
    result == (observed_fence >= interruption.fence && last_seq >= interruption.cutoff_seq
        && valid_custody)
}

}
