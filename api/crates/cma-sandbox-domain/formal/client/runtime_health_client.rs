use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox::runtime_health::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_observed_process(boot: &str, other: &str)
    requires boot@ != other@,
{
    let known = ObservedProcess {
        credential_delivered: true, credential_ready: true, agent_processes: 1, identity_matches: Some(true),
        recorded_boot: Some(boot), observed_boot: boot,
    };
    let same = observed_process(known);
    let replaced = observed_process(ObservedProcess { observed_boot: other, ..known });
    let first = observed_process(ObservedProcess { recorded_boot: None, ..known });
    let foreign = observed_process(ObservedProcess { identity_matches: Some(false), ..known });
    let unknown = observed_process(ObservedProcess { identity_matches: None, ..known });
    let unarmed = observed_process(ObservedProcess { credential_ready: false, ..known });
    let ghost exact = same == Some(true) && replaced == Some(false) && first == Some(true) && foreign is None && unknown is None && unarmed is None;
    assert(exact); // checks observed_process_rule with runtime_health_client::check_observed_process in runtime_health::only_the_own_runtime_reports_a_process
}

pub fn check_boot_record() {
    let first = BootObservation { same_process: Some(true), at: Some(10), updated_at: Some(10), recorded: false, revision: 3 };
    let written = boot_record(first);
    let kept = boot_record(BootObservation { recorded: true, ..first });
    let early = boot_record(BootObservation { at: Some(9), ..first });
    let replaced = boot_record(BootObservation { same_process: Some(false), ..first });
    let other = boot_record(BootObservation { same_process: None, ..first });
    let full = boot_record(BootObservation { revision: u64::MAX, ..first });
    let ghost exact = written == Some(BootRecord::Write { revision: 4 }) && kept == Some(BootRecord::Keep) && early is None && replaced is None && other is None && full is None;
    assert(exact); // checks boot_record_rule with runtime_health_client::check_boot_record in runtime_health::a_boot_is_recorded_once_by_its_own_process
}

pub fn check_boot_binding_match(binding: &RuntimeBinding, stale: &RuntimeBinding)
    requires binding.bound_at@ != stale.bound_at@,
{
    let stale = boot_binding_matches(Some(binding), stale);
    let missing = boot_binding_matches(None, binding);
    let present = boot_binding_matches(Some(binding), binding);
    assert(!stale && !missing && present); // checks boot_binding_match_rule with runtime_health_client::check_boot_binding_match in runtime_health::boot_requires_the_exact_retained_binding_before_report_validation
}

} // verus!
