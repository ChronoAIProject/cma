use crate::{completeness_contract::digest_valid, measured_prepare_rules::measured_bridge_resource_match_rule, measured_record_rules::measured_id_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn measured_repair_scope_rule(
    manifest: &MeasuredRepairManifest<'_>, current: &MeasuredRepairSource<'_>,
    requested_source: &str, requested_minute: u64, accepted: bool,
) -> bool {
    let identity = |scope: &MeasuredRepairSource<'_>| {
        (scope.stream@, scope.epoch@, scope.owner@, scope.issuer@, scope.namespace@, scope.sandbox@)
    };
    accepted == ((manifest.version, manifest.hold, manifest.minute, manifest.source@)
        == (1u8, None, requested_minute, requested_source@) && identity(&manifest.scope) == identity(current))
}

pub open spec fn measured_repair_predecessor_rule(
    head_event: &str, expected_event: &str, head_resource: MeasuredPrepareResource<'_>,
    original_resource: MeasuredPrepareResource<'_>, accepted: bool,
) -> bool {
    accepted == (head_event@ == expected_event@
        && measured_bridge_resource_match_rule(head_resource, original_resource, false, true)
        && measured_bridge_resource_match_rule(head_resource, original_resource, true, true))
}

pub open spec fn measured_repair_request_plan_rule(
    completed: bool, apply: bool, plan: MeasuredRepairRequestPlan,
) -> bool {
    &&& (plan is Complete) == completed
    &&& (plan is Apply) == (!completed && apply)
    &&& (plan is Preview) == (!completed && !apply)
}

pub open spec fn measured_repair_finish_rule<E>(
    work: Result<bool, E>, release: Result<(), E>, result: Result<bool, E>,
) -> bool {
    &&& (work matches Err(error) ==> result == Err(error))
    &&& (work is Ok ==> (release matches Err(error) ==> result == Err(error)))
    &&& (release is Ok ==> (work matches Ok(complete) ==> result == Ok(complete)))
}

pub open spec fn measured_repair_admission_rule(
    source: &str, predecessor: &str, evidence: &str, minute: u64, admitted: bool,
) -> bool {
    admitted == (measured_id_rule(source.spec_bytes(), true)
        && measured_id_rule(predecessor.spec_bytes(), true)
        && digest_valid(evidence@)
        && minute as int % 60 == 0
        && (minute as int + 60) * 1000 <= i64::MAX as int)
}

pub open spec fn measured_repair_attempt_rule(
    complete: Option<bool>, hold: Option<bool>, plan: MeasuredRepairAttempt,
) -> bool {
    &&& (plan is Corrupt) == complete.is_none()
    &&& (plan is Complete) == (complete == Some(true))
    &&& (plan is ReadHold) == (complete == Some(false) && hold.is_none())
    &&& (plan is Pending) == (complete == Some(false) && hold == Some(true))
    &&& (plan is Publish) == (complete == Some(false) && hold == Some(false))
}

}
