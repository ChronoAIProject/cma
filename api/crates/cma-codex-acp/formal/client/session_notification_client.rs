use cma_codex_acp::{
    live_provider_request, notification_consumed, notification_effect, session_close_identity,
    session_config_fields, session_failure_capability, session_generation_after_close,
    session_list_title, session_lookup, session_model_source, session_refresh, session_start,
    session_target_fields, validated_session_effort, wait_for_persist_flush,
    NotificationEffect, NotificationFields, SessionLookup, SessionModelSource,
    SessionParameterRefusal, SessionRefresh, SessionStart,
};
use vstd::prelude::*;

verus! {

pub fn notification_routing_preserves_session_identity_and_reply_policy() {
    let closed = notification_effect(NotificationFields { method: "thread/closed", thread: Some("thread-a"), thread_name: None, cwd: Some("/ignore") });
    let cwd = notification_effect(NotificationFields { method: "thread/settings/updated", thread: Some("thread-b"), thread_name: None, cwd: Some("/actual") });
    let placeholder = notification_effect(NotificationFields { method: "thread/name/updated", thread: Some("thread-c"), thread_name: Some("New Agent"), cwd: None });
    let absent = notification_effect(NotificationFields { method: "thread/closed", thread: None, thread_name: None, cwd: None });
    assert(closed == NotificationEffect::Retire("thread-a") && cwd == NotificationEffect::UpdateWorkspace { thread: "thread-b", cwd: "/actual" } && placeholder == NotificationEffect::DropPlaceholderIfPending("thread-c") && absent is Forward); // checks notification_effect_rule as session-notification-route with notice::notification_routing_preserves_session_identity_and_reply_policy in session_notification::tests::notification_admission
    let retired = notification_consumed(&NotificationEffect::Retire("thread-a"), false);
    let known = notification_consumed(&NotificationEffect::DropPlaceholderIfPending("thread-c"), true);
    let unknown = notification_consumed(&NotificationEffect::DropPlaceholderIfPending("thread-c"), false);
    let auth = notification_consumed(&NotificationEffect::LoginCompleted, false);
    assert(!retired && known && !unknown && auth); // checks notification_consumed_rule as session-notification-consumed with notice::notification_routing_preserves_session_identity_and_reply_policy in session_notification::tests::notification_admission
    let live = live_provider_request(Some(8u8), "account/chatgptAuthTokens/refresh");
    let gone = live_provider_request::<u8>(None, "item/fileChange/requestApproval");
    assert((live matches Some((proc, request)) && proc == 8u8 && request is Refresh) && gone.is_none()); // checks live_provider_request_rule as session-live-provider-request with notice::notification_routing_preserves_session_identity_and_reply_policy in session_notification::tests::notification_admission
}

pub fn session_config_keeps_requested_identity_and_refusal_order() {
    let target = session_target_fields(Some("session"), Some("model"));
    let no_session = session_target_fields(None, None);
    let no_model = session_target_fields(Some("session"), None);
    assert(target == Ok(("session", "model")) && no_session == Err(SessionParameterRefusal::Session) && no_model == Err(SessionParameterRefusal::Selection)); // checks session_target_fields_rule as session-target-fields with notice::session_config_keeps_requested_identity_and_refusal_order in session_notification::tests::configuration_admission
    let configuration = session_config_fields(Some("session"), Some("reasoning_effort"), Some("high"));
    let no_value = session_config_fields(Some("session"), Some("reasoning_effort"), None);
    let no_key = session_config_fields(Some("session"), None, None);
    assert(configuration == Ok(("session", "reasoning_effort", "high")) && no_key == Err(SessionParameterRefusal::Selection) && no_value == Err(SessionParameterRefusal::Value)); // checks session_config_fields_rule as session-config-fields with notice::session_config_keeps_requested_identity_and_refusal_order in session_notification::tests::configuration_admission
    let found = session_lookup("session", Some(14u8));
    let stale = session_lookup::<u8>("session", None);
    assert(found == SessionLookup::Found(14u8) && stale == SessionLookup::Missing("session")); // checks session_lookup_rule as session-lookup with notice::session_config_keeps_requested_identity_and_refusal_order in session_notification::tests::configuration_admission
    let models: &[&str] = &["different", "model", "model"];
    let cached = session_model_source(models, "model");
    let managed = session_model_source(models, "managed");
    assert(cached == SessionModelSource::Cached { index: 1 } && managed == SessionModelSource::FetchManaged { model: "managed" }); // checks session_model_source_rule as session-model-source with notice::session_config_keeps_requested_identity_and_refusal_order in session_notification::tests::configuration_admission
    let supported = validated_session_effort(Some(&["low", "high"]), "high");
    let refused = validated_session_effort(Some(&["low"]), "high");
    assert(supported == Some("high") && refused.is_none()); // checks validated_session_effort_rule as session-validated-effort with notice::session_config_keeps_requested_identity_and_refusal_order in session_notification::tests::configuration_admission
}

pub fn startup_and_close_only_change_the_intended_state() {
    let capabilities: &[Option<&str>] = &[None, Some("sessionFailure")];
    let unrelated: &[Option<&str>] = &[Some("SessionFailure")];
    let enabled = session_failure_capability(capabilities);
    let default = session_failure_capability(unrelated);
    assert(enabled && !default); // checks session_failure_capability_rule as session-failure-capability with notice::startup_and_close_only_change_the_intended_state in session_notification::tests::lifecycle_admission
    let started = session_start::<_, u8>(Ok(7u8));
    let rejected = session_start::<u8, _>(Err(9u8));
    assert(started == SessionStart::Ready(7u8) && rejected == SessionStart::Refuse { error: 9u8, reset_initialization: true }); // checks session_start_rule as session-start-result with notice::startup_and_close_only_change_the_intended_state in session_notification::tests::lifecycle_admission
    let set = session_refresh("session", true);
    let clear = session_refresh("session", false);
    assert(set == SessionRefresh::Mark("session") && clear == SessionRefresh::Clear("session")); // checks session_refresh_rule as session-refresh-mark with notice::startup_and_close_only_change_the_intended_state in session_notification::tests::lifecycle_admission
    let close = session_close_identity(Some("session"));
    let refused = session_close_identity(None);
    assert(close == Ok("session") && (refused matches Err(reason) && reason@ == "session/close requires sessionId"@)); // checks session_close_identity_rule as session-close-identity with notice::startup_and_close_only_change_the_intended_state in session_notification::tests::lifecycle_admission
    let current = session_generation_after_close(0);
    let last = session_generation_after_close(u64::MAX - 1);
    let exhausted = session_generation_after_close(u64::MAX);
    assert(current == Some(1u64) && last == Some(u64::MAX) && exhausted.is_none()); // checks session_generation_close_rule as session-close-generation with notice::startup_and_close_only_change_the_intended_state in session_notification::tests::lifecycle_admission
    let waiting = wait_for_persist_flush(1);
    let drained = wait_for_persist_flush(0);
    assert(waiting && !drained); // checks session_persist_flush_rule as session-persist-flush with notice::startup_and_close_only_change_the_intended_state in session_notification::tests::lifecycle_admission
    let name = 4u8;
    let preview = 7u8;
    let explicit = session_list_title(Some(&name), Some(&preview));
    let fallback = session_list_title(None, Some(&preview));
    let absent = session_list_title::<u8>(None, None);
    assert(explicit == Some(&name) && fallback == Some(&preview) && absent.is_none()); // checks session_list_title_rule as session-list-title with notice::startup_and_close_only_change_the_intended_state in session_notification::tests::lifecycle_admission
}

}
