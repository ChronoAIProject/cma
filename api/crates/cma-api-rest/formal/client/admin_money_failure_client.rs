use cma_api_rest::admin_money_failure_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_settings_body(kind: SettingsBodyKind, status: u16) {
    let result = settings_body_failure::<u8>(kind,status);
    assert(kind is Syntax ==> result == SettingsFailure::Body(status, "malformed-json", "The request body is not valid JSON.", "malformed_json")); // checks settings_body_failure_rule with admin_money_failure_client::check_settings_body in admin_money_refusals_preserve_public_metadata
    let media = settings_body_failure::<u8>(SettingsBodyKind::MissingMediaType, 415);
    let wrong = settings_body_failure::<u8>(SettingsBodyKind::Other, 422);
    assert(media == SettingsFailure::Body(415,"unsupported-media-type","The request must use the application/json media type.","unsupported_media_type") && wrong == SettingsFailure::Invalid(None));
}

pub fn check_settings_core(reason: AdminCoreFailure<u16>) {
    let result = settings_core_failure::<u16,u8>(reason);
    assert(result == SettingsFailure::NotAnOperator <==> reason is Forbidden); // checks settings_core_failure_rule with admin_money_failure_client::check_settings_core in admin_money_refusals_preserve_public_metadata
    let conflict = settings_core_failure::<u16,u8>(AdminCoreFailure::InvalidState);
    let budget = settings_core_failure::<u16,u8>(AdminCoreFailure::ModelBudgetWritesUnavailable);
    assert(conflict == SettingsFailure::Conflict && budget == SettingsFailure::BudgetWritesUnavailable);
}

pub fn check_settings_response(failure: SettingsFailure<u16>) {
    let result = settings_response(failure);
    assert(result.is_none() <==> failure is NotAnOperator); // checks settings_response_rule with admin_money_failure_client::check_settings_response in admin_money_refusals_preserve_public_metadata
    let unknown = settings_response(SettingsFailure::Invalid(Some(19u16)));
    let unavailable = settings_response(SettingsFailure::<u16>::Unavailable);
    assert(unknown == Some(((422,"invalid-request","The JSON body does not match the platform settings contract.","invalid_request"),Some(19))));
    assert(unavailable == Some(((503,"settings-unavailable","Platform settings could not be read or changed.","settings_unavailable"),None)));
}

pub fn check_settings_field(name: &str,names: &[&str]) {
    let index = settings_field_index(name,names);
    assert(index.is_some() ==> index.unwrap() < names@.len() && names@[index.unwrap() as int]@ == name@); // checks settings_field_index_rule with admin_money_failure_client::check_settings_field in admin_money_refusals_preserve_public_metadata
    let accepted = settings_field_index(name,&[name,name]);
    let refused = settings_field_index(name,&[]);
    assert(accepted == Some(0) && refused.is_none());
}

pub fn check_settings_unknown(field: Option<u16>) {
    let result = settings_unknown_guard(field);
    assert(field.is_some() ==> result == Err(field.unwrap())); // checks settings_unknown_guard_rule with admin_money_failure_client::check_settings_unknown in admin_money_refusals_preserve_public_metadata
    let accepted = settings_unknown_guard::<u16>(None);
    let refused = settings_unknown_guard(Some(17u16));
    assert(accepted == Ok(()) && refused == Err(17));
}

pub fn check_spend_service(service: Option<u16>) {
    let result = spend_read_service::<u16,u8>(service);
    assert(service.is_none() ==> result == Err(SpendFailure::Unavailable)); // checks spend_read_service_rule with admin_money_failure_client::check_spend_service in admin_money_refusals_preserve_public_metadata
    let accepted = spend_read_service::<u16,u8>(Some(15));
    let absent = spend_read_service::<u16,u8>(None);
    assert(accepted == Ok(15) && absent == Err(SpendFailure::Unavailable));
}

pub fn check_spend_core(reason: AdminCoreFailure<u16>) {
    let result = spend_core_failure(reason);
    assert(reason is Forbidden ==> result == SpendFailure::NotAnOperator); // checks spend_core_failure_rule with admin_money_failure_client::check_spend_core in admin_money_refusals_preserve_public_metadata
    let invalid = spend_core_failure(AdminCoreFailure::InvalidRequest(17u16));
    let writes = spend_core_failure(AdminCoreFailure::<u16>::ModelBudgetWritesUnavailable);
    assert(invalid == SpendFailure::Invalid(Some(17)) && writes == SpendFailure::WritesUnavailable);
}

pub fn check_spend_response(failure: SpendFailure<u16>) {
    let result = spend_response(failure);
    assert(failure is NotAnOperator ==> result.is_none()); // checks spend_response_rule with admin_money_failure_client::check_spend_response in admin_money_refusals_preserve_public_metadata
    let invalid = spend_response(SpendFailure::Invalid(Some(17u16)));
    let unavailable = spend_response(SpendFailure::<u16>::Unavailable);
    assert(invalid == Some(((422,"invalid-request","The observation does not match the platform spend contract.","invalid_request"),Some(17))));
    assert(unavailable == Some(((503,"platform-spend-unavailable","Platform spend accounting could not be read or changed.","platform_spend_unavailable"),None)));
}

pub fn check_admission_failure(surface: AdmissionSurface,reason: AdminCoreFailure<u8>) {
    let result = admission_failure(surface,reason);
    assert(reason is Forbidden ==> result == AdmissionReply::NotAnOperator); // checks admission_failure_rule with admin_money_failure_client::check_admission_failure in admin_money_refusals_preserve_public_metadata
    let pending = admission_failure(AdmissionSurface::PendingHomes,AdminCoreFailure::<u8>::Other);
    let ceilings = admission_failure(AdmissionSurface::Ceilings,AdminCoreFailure::<u8>::Other);
    assert(pending == AdmissionReply::Problem((503,"pending-homes-unavailable","Pending homes could not be reconciled. Read the current state before retrying an uncertain command.","pending_homes_unavailable"),Some(60)));
    assert(ceilings == AdmissionReply::Problem((503,"admission-ceilings-unavailable","Admission ceilings could not be read or changed. Read the current state before retrying an uncertain command.","admission_ceilings_unavailable"),None));
}

}
