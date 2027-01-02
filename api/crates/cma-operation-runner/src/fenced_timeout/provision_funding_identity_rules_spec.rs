verus! {

pub open spec fn provision_funding_generation_result(
    provisioned: Option<u64>, bound: Option<u64>, high_water: u64, generation: u64,
) -> bool {
    (provisioned == Some(generation))
        || (provisioned is None && bound == Some(generation))
        || (provisioned is None && bound is None
            && generation >= 1 && generation >= high_water
            && (generation == 1 || generation == high_water))
}

pub open spec fn provision_funding_reservation_result(
    source: FundingReservationSource<'_>,
    result: Option<FundingReservationIdentity<'_>>,
) -> bool {
    match result {
        None => source.slot == u64::MAX,
        Some(selected) => selected.slot as int == source.slot as int + 1
            && ((source.source_fence == Some(selected.fence)
                && selected.operation@ == source.source_operation@)
                || (source.source_fence is None && selected.fence == 1
                    && selected.operation@ == source.funding_operation@)),
    }
}

pub open spec fn provision_funding_runtime_result(
    generation: u64, saved: u64, binding: Option<Option<u64>>, pinned: bool, result: bool,
) -> bool {
    result <==> (generation == saved && (binding is None
        || (binding matches Some(Some(bound)) && bound == generation)
        || ((binding matches Some(None)) && !pinned)))
}

pub open spec fn provision_funding_runtime_receipt_result(
    expected: FundingRuntimeIdentity<'_>,
    actual: FundingRuntimeIdentity<'_>,
    until: u64,
    result: Option<u64>,
) -> bool {
    let exact = expected.sandbox@ == actual.sandbox@
        && expected.owner@ == actual.owner@
        && expected.generation == actual.generation;
    (exact && result == Some(until)) || (!exact && result is None)
}

pub open spec fn provision_funding_owner_result(owner: (&str, &str), sandbox: (&str, &str), exact: bool) -> bool {
    exact <==> (owner.0@ == owner.1@ && sandbox.0@ == sandbox.1@)
}

pub open spec fn provision_funding_source_result(
    sandbox: &str, lease: Option<(&str, u64)>, result: FundingOperationSource<'_>,
) -> bool {
    match result {
        FundingOperationSource::Lease(operation, fence) =>
            lease matches Some((original, origin)) && operation@ == original@ && fence == origin,
        FundingOperationSource::Initial(original, fence) =>
            lease is None && original@ == sandbox@ && fence == 1,
    }
}

pub open spec fn provision_funding_maximum_result(
    cpu: u32, memory: u32, home_disk: Option<u32>, maximum: FundingMaximum,
) -> bool {
    maximum.running && maximum.cpu_millis == cpu && maximum.memory_mib == memory
        && (home_disk == Some(maximum.disk_gib)
            || (home_disk is None && maximum.disk_gib == 0))
}

}
