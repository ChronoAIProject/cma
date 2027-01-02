use cma_operation_runner::fenced_timeout::provision_funding_identity_rules::{
    provision_funding_generation, provision_funding_maximum, provision_funding_owner,
    provision_funding_reservation, provision_funding_runtime, provision_funding_runtime_receipt,
    provision_funding_source, provision_funding_generation_result, provision_funding_owner_result,
    provision_funding_reservation_result, provision_funding_runtime_receipt_result,
    provision_funding_runtime_result, provision_funding_source_result, FundingMaximum,
    FundingOperationSource, FundingReservationSource, FundingRuntimeIdentity,
};
use vstd::prelude::*;

verus! {

pub fn check_provision_funding_source() {
    let initial = provision_funding_source("sandbox", None);
    proof! {
        reveal_strlit("sandbox");
        reveal(provision_funding_source_result);
    }
    assert(initial matches FundingOperationSource::Initial(original, fence) && original@ == "sandbox"@ && fence == 1); // checks provision_funding_source_result with provision_funding_identity_client::check_provision_funding_source in fenced_timeout::provision_funding_identity::funding_source_keeps_the_lease_or_the_initial_marker
}

pub fn check_lease_keeps_the_operation_and_fence() {
    let operation = "operation";
    let sandbox = "sandbox";
    let leased = provision_funding_source(sandbox, Some((operation, 9)));
    let fence_one = provision_funding_source(sandbox, Some((operation, 1)));
    proof! {
        reveal_strlit("sandbox");
        reveal_strlit("operation");
        reveal(provision_funding_source_result);
    }
    assert(operation@ == "operation"@);
    assert(sandbox@ == "sandbox"@);
    assert(leased matches FundingOperationSource::Lease(found, 9) && found@ == operation@);
    assert(fence_one matches FundingOperationSource::Lease(found, 1) && found@ == operation@);
}

pub fn check_provision_funding_maximum() {
    let maximum = provision_funding_maximum(10, 20, None);
    assert(maximum.running && maximum.cpu_millis == 10 && maximum.memory_mib == 20 && maximum.disk_gib == 0); // checks provision_funding_maximum_result with provision_funding_identity_client::check_provision_funding_maximum in fenced_timeout::provision_funding_identity::funding_maximum_keeps_compute_and_optional_home_capacity
}

pub fn check_home_capacity_is_the_quote_disk() {
    let present = provision_funding_maximum(10, 20, Some(64));
    let empty = provision_funding_maximum(11, 21, Some(0));
    assert(present == FundingMaximum { running: true, cpu_millis: 10, memory_mib: 20, disk_gib: 64 });
    assert(empty.running && empty.cpu_millis == 11 && empty.memory_mib == 21 && empty.disk_gib == 0);
}

pub fn check_provision_funding_generation() {
    let pinned = provision_funding_generation(Some(7), Some(4), 9);
    let bound_only = provision_funding_generation(None, Some(4), 9);
    let marked = provision_funding_generation(None, None, 9);
    let floor_one = provision_funding_generation(None, None, 1);
    let floor = provision_funding_generation(None, None, 0);
    proof! {
        reveal(provision_funding_generation_result);
    }
    assert(floor_one == 1);
    assert(pinned == 7 && bound_only == 4 && marked == 9 && floor == 1); // checks provision_funding_generation_result with provision_funding_identity_client::check_provision_funding_generation in fenced_timeout::provision_funding_identity::funding_generation_prefers_the_pinned_value_then_the_bound_value_then_the_high_water
}

pub fn check_provision_funding_reservation() {
    let funding = "funding";
    let operation = "operation";
    let stopped = provision_funding_reservation(FundingReservationSource {
        slot: u64::MAX,
        funding_operation: funding,
        source_operation: operation,
        source_fence: Some(4),
    });
    let advanced = provision_funding_reservation(FundingReservationSource {
        slot: 7,
        funding_operation: funding,
        source_operation: operation,
        source_fence: Some(4),
    });
    let fallback = provision_funding_reservation(FundingReservationSource {
        slot: 7,
        funding_operation: funding,
        source_operation: operation,
        source_fence: None,
    });
    proof! {
        reveal_strlit("funding");
        reveal_strlit("operation");
        reveal(provision_funding_reservation_result);
    }
    assert(funding@ == "funding"@ && operation@ == "operation"@);
    assert(stopped is None);
    assert(advanced matches Some(selected) && selected.slot == 8 && selected.fence == 4 && selected.operation@ == operation@);
    assert(fallback matches Some(selected) && selected.slot == 8 && selected.operation@ == funding@ && selected.fence == 1); // checks provision_funding_reservation_result with provision_funding_identity_client::check_provision_funding_reservation in fenced_timeout::provision_funding_identity::funding_reservation_advances_the_slot_or_keeps_the_funding_operation
}

pub fn check_provision_funding_owner() {
    let same = provision_funding_owner(("owner", "owner"), ("sandbox", "sandbox"));
    let other_owner = provision_funding_owner(("owner", "other"), ("sandbox", "sandbox"));
    let other_sandbox = provision_funding_owner(("owner", "owner"), ("sandbox", "other"));
    proof! {
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("other");
        reveal(provision_funding_owner_result);
    }
    assert(!other_owner);
    assert(!other_sandbox);
    assert(same); // checks provision_funding_owner_result with provision_funding_identity_client::check_provision_funding_owner in fenced_timeout::provision_funding_identity::funding_owner_requires_the_same_owner_and_sandbox
}

pub fn check_provision_funding_runtime() {
    let open = provision_funding_runtime(7, 7, None, false);
    let matched = provision_funding_runtime(7, 7, Some(Some(7)), true);
    let drifted = provision_funding_runtime(7, 7, Some(Some(6)), false);
    let historical = provision_funding_runtime(7, 7, Some(None), false);
    let pinned = provision_funding_runtime(7, 7, Some(None), true);
    let saved = provision_funding_runtime(7, 8, None, false);
    proof! {
        reveal(provision_funding_runtime_result);
    }
    assert(!drifted && !pinned && !saved);
    assert(open && matched && historical); // checks provision_funding_runtime_result with provision_funding_identity_client::check_provision_funding_runtime in fenced_timeout::provision_funding_identity::funding_runtime_accepts_the_saved_generation_and_its_binding
}

pub fn check_provision_funding_runtime_receipt() {
    let expected = FundingRuntimeIdentity { sandbox: "sandbox", owner: "owner", generation: 7 };
    let actual = FundingRuntimeIdentity { sandbox: "sandbox", owner: "owner", generation: 7 };
    let ghost expected_g = expected;
    let ghost actual_g = actual;
    let foreign = FundingRuntimeIdentity { sandbox: "other", owner: "owner", generation: 7 };
    let ghost foreign_g = foreign;
    proof! {
        reveal_strlit("sandbox");
        reveal_strlit("owner");
        reveal_strlit("other");
        reveal(provision_funding_runtime_receipt_result);
    }
    assert(expected_g == expected && actual_g == actual && foreign_g == foreign);
    assert(expected_g.sandbox@ == "sandbox"@ && expected_g.owner@ == "owner"@ && expected_g.generation == 7);
    assert(actual_g.sandbox@ == expected_g.sandbox@ && actual_g.owner@ == expected_g.owner@ && actual_g.generation == expected_g.generation);
    assert(foreign_g.sandbox@ == "other"@ && foreign_g.owner@ == "owner"@ && foreign_g.generation == 7);
    let matched = provision_funding_runtime_receipt(expected, actual, 30);
    let rejected = provision_funding_runtime_receipt(
        FundingRuntimeIdentity { sandbox: "sandbox", owner: "owner", generation: 7 },
        foreign,
        30,
    );
    assert(rejected is None);
    assert(matched == Some(30)); // checks provision_funding_runtime_receipt_result with provision_funding_identity_client::check_provision_funding_runtime_receipt in fenced_timeout::provision_funding_identity::funding_runtime_receipt_returns_the_cutoff_only_for_the_same_identity
}

}
