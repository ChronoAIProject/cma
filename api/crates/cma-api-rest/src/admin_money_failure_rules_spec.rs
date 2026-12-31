verus! {

pub open spec fn settings_body_failure_rule<F>(kind: SettingsBodyKind,status: u16,result: SettingsFailure<F>) -> bool {
    &&& (kind is Syntax ==> result == SettingsFailure::Body(status,"malformed-json","The request body is not valid JSON.","malformed_json"))
    &&& (kind is MissingMediaType ==> result == SettingsFailure::Body(status,"unsupported-media-type","The request must use the application/json media type.","unsupported_media_type"))
    &&& (kind is Other && status == 413 ==> result == SettingsFailure::Body(status,"request-too-large","The request body exceeds what this service accepts.","request_too_large"))
    &&& (kind is Other && status != 413 ==> result == SettingsFailure::Invalid(None))
}

pub open spec fn settings_core_failure_rule<D,F>(reason: AdminCoreFailure<D>, result: SettingsFailure<F>) -> bool {
    &&& (result == SettingsFailure::BudgetWritesUnavailable <==> reason is ModelBudgetWritesUnavailable)
    &&& (result == SettingsFailure::NotAnOperator <==> reason is Forbidden)
    &&& (result == SettingsFailure::Invalid(None) <==> reason is InvalidRequest || reason is InvalidPressurePolicy)
    &&& (result == SettingsFailure::Conflict <==> reason is InvalidState)
    &&& (result == SettingsFailure::Unavailable <==> !(reason is ModelBudgetWritesUnavailable || reason is Forbidden || reason is InvalidRequest || reason is InvalidPressurePolicy || reason is InvalidState))
}

pub open spec fn settings_response_rule<F>(failure: SettingsFailure<F>, result: Option<(MoneyProblem,Option<F>)>) -> bool {
    &&& (result.is_none() <==> failure is NotAnOperator)
    &&& (match failure {
        SettingsFailure::Body(status,slug,detail,code) => result == Some(((status,slug,detail,code),None)),
        SettingsFailure::Invalid(field) => result == Some(((422,"invalid-request","The JSON body does not match the platform settings contract.","invalid_request"),field)),
        _ => true,
    })
    &&& (failure is Conflict ==> result == Some(((409,"settings-conflict","Platform settings changed before this operation completed.","settings_conflict"),None)))
    &&& (failure is Unavailable ==> result == Some(((503,"settings-unavailable","Platform settings could not be read or changed.","settings_unavailable"),None)))
    &&& (failure is BudgetWritesUnavailable ==> result == Some(((503,"model-budget-writes-unavailable","Saving spend controls is not available yet.","model_budget_writes_unavailable"),None)))
}

pub open spec fn settings_field_index_rule(name: &str,names: &[&str], result: Option<usize>) -> bool {
    &&& (result.is_none() <==> forall|i:int| 0 <= i < names@.len() ==> (#[trigger] names@[i])@ != name@)
    &&& (result.is_some() ==> result.unwrap() < names@.len() && names@[result.unwrap() as int]@ == name@)
    &&& (result.is_some() ==> forall|i:int| 0 <= i < result.unwrap() ==> (#[trigger] names@[i])@ != name@)
}

pub open spec fn settings_unknown_guard_rule<F>(unknown: Option<F>, result: Result<(),F>) -> bool {
    &&& (unknown.is_none() <==> result == Ok(()))
    &&& (unknown.is_some() ==> result == Err(unknown.unwrap()))
}

pub open spec fn spend_read_service_rule<S,D>(service:Option<S>,result: Result<S,SpendFailure<D>>) -> bool {
    &&& (service.is_none() ==> result == Err(SpendFailure::Unavailable))
    &&& (service.is_some() ==> result == Ok(service.unwrap()))
}

pub open spec fn spend_core_failure_rule<D>(reason: AdminCoreFailure<D>, result: SpendFailure<D>) -> bool {
    &&& (result == SpendFailure::NotAnOperator <==> reason is Forbidden)
    &&& (result == SpendFailure::WritesUnavailable <==> reason is ModelBudgetWritesUnavailable)
    &&& (match reason { AdminCoreFailure::InvalidRequest(detail) => result == SpendFailure::Invalid(Some(detail)), _ => true })
    &&& (result == SpendFailure::Unavailable <==> !(reason is Forbidden || reason is ModelBudgetWritesUnavailable || reason is InvalidRequest))
}

pub open spec fn spend_response_rule<D>(failure: SpendFailure<D>, result: Option<(MoneyProblem,Option<D>)>) -> bool {
    &&& (result.is_none() <==> failure is NotAnOperator)
    &&& (match failure { SpendFailure::Invalid(detail) => result == Some(((422,"invalid-request","The observation does not match the platform spend contract.","invalid_request"),detail)), _=>true })
    &&& (failure is WritesUnavailable ==> result == Some(((503,"model-budget-writes-unavailable","Saving spend controls is not available yet.","model_budget_writes_unavailable"),None)))
    &&& (failure is Unavailable ==> result == Some(((503,"platform-spend-unavailable","Platform spend accounting could not be read or changed.","platform_spend_unavailable"),None)))
}

pub open spec fn admission_status<D>(surface: AdmissionSurface,reason: AdminCoreFailure<D>) -> u16 {
    if reason is InvalidRequest { 422 }
    else if reason is InvalidState { 409 }
    else { 503 }
}

pub open spec fn admission_text<D>(surface: AdmissionSurface, reason: AdminCoreFailure<D>) -> (&'static str,&'static str,&'static str) {
    if reason is AdmissionCeilingsWritesUnavailable && !(surface is Control) {
        ("admission-ceilings-writes-unavailable","Saving admission ceilings is not available yet.","admission_ceilings_writes_unavailable")
    } else if reason is InvalidRequest {
        match surface {
            AdmissionSurface::Control => ("invalid-admission-control","Supply a bounded reason and the expected admission revision.","invalid_request"),
            AdmissionSurface::Ceilings => ("invalid-admission-ceilings","Supply valid ceilings, a bounded reason and the expected ceilings revision.","invalid_request"),
            AdmissionSurface::PendingHomes => ("invalid-pending-homes-reconciliation","Supply a bounded reason and a nonnegative observed pending count.","invalid_request"),
        }
    } else if reason is InvalidState {
        match surface {
            AdmissionSurface::Control => ("admission-control-conflict","Admission control changed. Read the current state before issuing a new command.","admission_control_conflict"),
            AdmissionSurface::Ceilings => ("admission-ceilings-conflict","Admission ceilings changed. Read the current state before issuing a new command.","admission_ceilings_conflict"),
            AdmissionSurface::PendingHomes => ("pending-homes-conflict","The pending home counter changed. Read the current state before issuing a new command.","pending_homes_conflict"),
        }
    } else {
        match surface {
            AdmissionSurface::Control => ("admission-control-unavailable","Admission control could not be read or changed. Read the current state before retrying an uncertain command.","admission_control_unavailable"),
            AdmissionSurface::Ceilings => ("admission-ceilings-unavailable","Admission ceilings could not be read or changed. Read the current state before retrying an uncertain command.","admission_ceilings_unavailable"),
            AdmissionSurface::PendingHomes => ("pending-homes-unavailable","Pending homes could not be reconciled. Read the current state before retrying an uncertain command.","pending_homes_unavailable"),
        }
    }
}

pub open spec fn admission_failure_rule<D>(surface: AdmissionSurface,reason: AdminCoreFailure<D>,result: AdmissionReply) -> bool {
    &&& (result == AdmissionReply::NotAnOperator <==> reason is Forbidden)
    &&& (result == AdmissionReply::ControlWritesUnavailable <==> surface is Control && reason is AdmissionControlWritesUnavailable)
    &&& (result is Problem <==> !(reason is Forbidden || (surface is Control && reason is AdmissionControlWritesUnavailable)))
    &&& (match result {
        AdmissionReply::Problem(metadata,retry) => {
            &&& metadata.0 == admission_status(surface,reason)
            &&& (metadata.1,metadata.2,metadata.3) == admission_text(surface,reason)
            &&& (retry == Some(60) <==> surface is PendingHomes && metadata.0 == 503)
            &&& (retry.is_none() <==> !(surface is PendingHomes && metadata.0 == 503))
        },
        _ => true,
    })
}

}
