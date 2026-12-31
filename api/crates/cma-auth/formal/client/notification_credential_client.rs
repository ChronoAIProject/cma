use cma_auth::auth::notification_credential::*;
use cma_types::resource_access::CredentialSource;
use vstd::prelude::*;

verus! {

pub fn check_notification_request(method: &str, path: &str) {
    let plan = notification_request(method, path);
    let list = notification_request("GET", "/api/v1/notifications");
    let item = notification_request("GET", "/api/v1/notifications/{id}");
    let read = notification_request("PUT", "/api/v1/notifications/{id}/read");
    let all = notification_request("POST", "/api/v1/notifications/read-all");
    let display = notification_request("PUT", "/api/v1/notifications/{id}/presentation");
    let admin = notification_request("POST", "/api/v1/admin/notifications");
    let other_verb = notification_request("GET", "/api/v1/notifications/read-all");
    assert((plan matches Some(NotificationRequest::Read) ==> method@ == "GET"@) && (list matches Some(NotificationRequest::Read)) && (item matches Some(NotificationRequest::Read)) && (read matches Some(NotificationRequest::Write)) && (all matches Some(NotificationRequest::Write)) && (display matches Some(NotificationRequest::Write)) && admin is None && other_verb is None); // checks notification_request_rule with notification_credential_client::check_notification_request in notification_credential::only_mounted_inbox_methods_receive_evidence
}

pub fn check_notification_credential_plan(source: &CredentialSource<u64>, body: &u64, wrong: &u64) {
    let browser = Some(("subject", "subject", body));
    let retained = CredentialSource::<u64>::Retained;
    let independent = CredentialSource::Independent { expires_at: Some(47u64) };
    let observe = notification_credential_plan(NotificationRequest::Read, "subject", &retained, false, false, None, browser, false);
    let recheck = notification_credential_plan(NotificationRequest::Write, "subject", &retained, false, false, None, browser, true);
    let no_origin = notification_credential_plan(NotificationRequest::Write, "subject", &retained, false, false, None, browser, false);
    let foreign_owner = notification_credential_plan(NotificationRequest::Write, "subject", &retained, false, false, None, Some(("other", "subject", wrong)), true);
    let foreign_login = notification_credential_plan(NotificationRequest::Read, "subject", &retained, false, false, None, Some(("subject", "other", wrong)), true);
    let key = notification_credential_plan(NotificationRequest::Write, "subject", &independent, false, false, Some("key-id"), browser, false);
    let bearer = notification_credential_plan(NotificationRequest::Read, "subject", &independent, false, false, None, browser, true);
    let proxy = notification_credential_plan(NotificationRequest::Read, "subject", &retained, false, true, None, browser, true);
    let bound = notification_credential_plan(NotificationRequest::Write, "subject", source, true, false, Some("key-id"), browser, true);
    assert((observe matches NotificationCredentialPlan::Attach(NotificationCredentialClass::Browser)) && (recheck matches NotificationCredentialPlan::RecheckBrowser(original) && original == body) && no_origin is Refuse && foreign_owner is Refuse && foreign_login is Refuse && (key matches NotificationCredentialPlan::Attach(NotificationCredentialClass::PersonalKey)) && bearer is Refuse && proxy is Refuse && bound is Refuse); // checks notification_credential_plan_rule with notification_credential_client::check_notification_credential_plan in notification_credential::credential_class_uses_original_key_or_same_subject_browser
}

}
