use billing_payload::{
    billing_amount_rules::*,
    usage_amount::{Allocation, UsageTotals},
};
use vstd::prelude::*;

verus! {

pub fn billing_rejects_a_changed_quantity_and_keeps_refusal_order() {
    let allocation = Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 };
    let correct = UsageTotals {
        uptime_seconds: 10, cpu_millis_seconds: 20, memory_mib_seconds: 30, disk_gib_seconds: 40,
    };
    let changed = UsageTotals {
        uptime_seconds: 10, cpu_millis_seconds: 20, memory_mib_seconds: 31, disk_gib_seconds: 40,
    };
    let inverted = retained_billing_interval(20, 10, &allocation, &changed);
    let overflow = retained_billing_interval(0, u64::MAX, &allocation, &changed);
    let refused = retained_billing_interval(10, 20, &allocation, &changed);
    let accepted = retained_billing_interval(10, 20, &allocation, &correct);
    assert(inverted is Inverted && overflow is Overflow // checks retained_billing_interval_rule as retained_billing_interval with billing_amount_rules::billing_rejects_a_changed_quantity_and_keeps_refusal_order in billing_amount_rules::billing_rejects_a_changed_quantity_and_keeps_refusal_order
        && refused is QuantityMismatch && accepted is Admitted);
}

pub fn zero_is_omitted_and_one_is_kept() {
    let zero = billing_positive_amount(BilledResource::Memory, 0);
    let one = billing_positive_amount(BilledResource::Memory, 1);
    assert(zero.is_none() && (one matches Some(line) // checks billing_positive_amount_rule as billing_positive_amount with billing_amount_rules::zero_is_omitted_and_one_is_kept in billing_amount_rules::zero_is_omitted_and_one_is_kept
        && line.resource is Memory && line.amount == 1));
}

pub fn billing_preserves_resource_order() {
    let totals = UsageTotals {
        uptime_seconds: 10, cpu_millis_seconds: 20, memory_mib_seconds: 30, disk_gib_seconds: 40,
    };
    let billed = billing_metric_order(&totals);
    assert((billed@[0] matches Some(cpu) && cpu.resource is Cpu && cpu.amount == 20) // checks billing_metric_order_rule as billing_metric_order with billing_amount_rules::billing_preserves_resource_order in billing_amount_rules::billing_preserves_resource_order
        && (billed@[1] matches Some(memory) && memory.resource is Memory && memory.amount == 30)
        && (billed@[2] matches Some(disk) && disk.resource is Disk && disk.amount == 40));
}

pub fn cap_is_inclusive() {
    let last = billing_provider_limit(1000);
    let first_refusal = billing_provider_limit(1001);
    assert(last && !first_refusal); // checks billing_provider_limit_rule as billing_provider_limit with billing_amount_rules::cap_is_inclusive in billing_amount_rules::cap_is_inclusive
}


pub fn chooses_existing_provider_codes() {
    let cpu = billing_metric_code(BilledResource::Cpu);
    let memory = billing_metric_code(BilledResource::Memory);
    let disk = billing_metric_code(BilledResource::Disk);
    proof {
        reveal_strlit("cma_sandbox_cpu_millis_seconds");
        reveal_strlit("cma_sandbox_memory_mib_seconds");
        reveal_strlit("cma_sandbox_disk_gib_seconds");
    }
    assert(cpu@ == "cma_sandbox_cpu_millis_seconds"@ // checks billing_metric_code_rule as billing_metric_code with billing_amount_rules::chooses_existing_provider_codes in billing_amount_rules::chooses_existing_provider_codes
        && memory@ == "cma_sandbox_memory_mib_seconds"@
        && disk@ == "cma_sandbox_disk_gib_seconds"@);
}

pub fn charges_only_for_the_current_utc_slice() {
    let allocation = Allocation { running: true, cpu_millis: 1500, memory_mib: 0, disk_gib: 10 };
    let first = billing_slice(86_390, 86_410, &allocation).unwrap().unwrap();
    let second = billing_slice(86_400, 86_410, &allocation).unwrap().unwrap();
    let empty = billing_slice(86_410, 86_410, &allocation);
    assert(first.window.from == 86_390 && first.window.to == 86_400 && first.window.timestamp == 86_399 // checks billing_slice_rule as billing_slice with billing_amount_rules::charges_only_for_the_current_utc_slice in billing_amount_rules::charges_only_for_the_current_utc_slice
        && (first.charges@[0] matches Some(cpu) && cpu.resource is Cpu && cpu.amount == 15_000)
        && first.charges@[1].is_none()
        && (first.charges@[2] matches Some(disk) && disk.resource is Disk && disk.amount == 100)
        && second.window.to == 86_410 && second.window.timestamp == 86_409
        && empty matches Ok(None));
}


pub fn preserves_original_billing_error_texts() {
    let admitted = billing_interval_error(BillingInterval::Admitted);
    let inverted = billing_interval_error(BillingInterval::Inverted);
    let overflow = billing_interval_error(BillingInterval::Overflow);
    let mismatch = billing_interval_error(BillingInterval::QuantityMismatch);
    proof {
        reveal_strlit("invalid_usage_interval");
        reveal_strlit("usage_overflow");
        reveal_strlit("usage_quantity_mismatch");
    }
    assert(admitted.is_none() // checks billing_interval_error_rule as billing_interval_error with billing_amount_rules::preserves_original_billing_error_texts in billing_amount_rules::preserves_original_billing_error_texts
        && (inverted matches Some(message) && message@ == "invalid_usage_interval"@)
        && (overflow matches Some(message) && message@ == "usage_overflow"@)
        && (mismatch matches Some(message) && message@ == "usage_quantity_mismatch"@));
}

}
