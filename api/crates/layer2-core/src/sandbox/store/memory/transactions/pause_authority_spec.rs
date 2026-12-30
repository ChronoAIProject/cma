vstd::prelude::verus! {

pub open spec fn pause_lineage(lineage: PauseLineage<'_>) -> (Seq<char>, Seq<char>, u8, u64, i64) {
    (lineage.sandbox@, lineage.operation@, lineage.kind, lineage.original_fence, lineage.deadline_ms)
}

pub open spec fn pause_target(target: PauseTarget<'_>) -> (Seq<char>, Seq<char>, u64, Seq<char>) {
    (target.runtime@, target.boot@, target.generation, target.home@)
}

pub open spec fn pause_authority_result(
    original: PauseLineage<'_>,
    current: PauseLineage<'_>,
    admitted_target: PauseTarget<'_>,
    current_target: PauseTarget<'_>,
    result: bool,
) -> bool {
    result <==> (pause_lineage(current) == pause_lineage(original)
        && pause_target(current_target) == pause_target(admitted_target))
}

pub open spec fn expired_pause_claim_result(
    incumbent: &str,
    receiver: &str,
    expiry_ms: i64,
    now_ms: i64,
    result: ExpiredPauseClaim,
) -> bool {
    (result is Live <==> now_ms < expiry_ms)
        && (result is Reacquire <==> now_ms >= expiry_ms && receiver@ == incumbent@)
        && (result is TakeOver <==> now_ms >= expiry_ms && receiver@ != incumbent@)
}

} // verus!
