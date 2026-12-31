verus! {

pub open spec fn retry_failure_label(failure: WorkRetryFailure, label: &str) -> bool {
    &&& (failure is Waiting <==> label@ == "waiting"@)
    &&& (failure is Transient <==> label@ == "transient"@)
    &&& (failure is ExternalAction <==> label@ == "external_action"@)
}

pub open spec fn retry_failure_budget(failure: WorkRetryFailure, budget: u32) -> bool {
    budget == if failure is ExternalAction { 3u32 } else { 12u32 }
}

pub open spec fn work_retry_nanos_result(
    class: WorkRetryClass, budget: u32, attempts: u32, base: u128,
    result: (u128, bool),
) -> bool {
    let exhausted = class is Maintenance && attempts >= budget;
    let initial: u32 = if class is Interactive { 2 } else { 0 };
    let growth = if attempts <= initial { 1int }
        else if attempts == initial + 1 { 2int }
        else if attempts == initial + 2 { 4int }
        else if attempts == initial + 3 { 8int }
        else { 16int };
    let ceiling = if base > 300_000_000_000 { base as int } else { 300_000_000_000int };
    let scaled = base as int * growth;
    let backoff = if scaled < ceiling { scaled } else { ceiling };
    let probe = if base > 1_800_000_000_000 { base as int } else { 1_800_000_000_000int };
    &&& result.1 == exhausted
    &&& result.0 as int == if exhausted { probe } else { backoff }
    &&& result.0 >= base
    &&& result.0 <= if base > 1_800_000_000_000 { base } else { 1_800_000_000_000u128 }
}

}
