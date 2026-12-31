use super::*;

#[test]
fn notification_admission() {
    let notice = |method, thread, thread_name, cwd| NotificationFields {
        method,
        thread,
        thread_name,
        cwd,
    };
    assert!(matches!(
        notification_effect(notice("thread/closed", Some("t"), None, None)),
        NotificationEffect::Retire("t")
    ));
    assert!(matches!(
        notification_effect(notice("thread/closed", None, None, None)),
        NotificationEffect::Forward
    ));
    assert!(matches!(
        notification_effect(notice(
            "thread/settings/updated",
            Some("thread"),
            None,
            Some("/repo")
        )),
        NotificationEffect::UpdateWorkspace {
            thread: "thread",
            cwd: "/repo"
        }
    ));
    assert!(matches!(
        notification_effect(notice(
            "thread/name/updated",
            Some("thread"),
            Some("New Agent"),
            None
        )),
        NotificationEffect::DropPlaceholderIfPending("thread")
    ));
    assert!(notification_consumed(
        &NotificationEffect::LoginCompleted,
        false
    ));
    assert!(notification_consumed(
        &NotificationEffect::DropPlaceholderIfPending("thread"),
        true
    ));
    assert!(!notification_consumed(
        &NotificationEffect::DropPlaceholderIfPending("thread"),
        false
    ));
    assert!(!notification_consumed(
        &NotificationEffect::Retire("thread"),
        true
    ));
    assert!(matches!(
        live_provider_request(Some(7), "account/chatgptAuthTokens/refresh"),
        Some((7, crate::session_rules::ProviderRequest::Refresh))
    ));
    assert!(live_provider_request::<u8>(None, "account/chatgptAuthTokens/refresh").is_none());
}

#[test]
fn configuration_admission() {
    assert!(matches!(
        session_target_fields(Some("thread"), Some("model")),
        Ok(("thread", "model"))
    ));
    assert!(matches!(
        session_target_fields(None, None),
        Err(SessionParameterRefusal::Session)
    ));
    assert!(matches!(
        session_target_fields(Some("thread"), None),
        Err(SessionParameterRefusal::Selection)
    ));
    assert!(matches!(
        session_config_fields(Some("thread"), Some("model"), None),
        Err(SessionParameterRefusal::Value)
    ));
    assert!(matches!(
        session_config_fields(Some("thread"), Some("model"), Some("name")),
        Ok(("thread", "model", "name"))
    ));
    assert!(matches!(
        session_lookup("thread", Some(11)),
        SessionLookup::Found(11)
    ));
    assert!(matches!(
        session_lookup::<u8>("thread", None),
        SessionLookup::Missing("thread")
    ));
    assert!(matches!(
        session_model_source(&["other", "model", "model"], "model"),
        SessionModelSource::Cached { index: 1 }
    ));
    assert!(matches!(
        session_model_source(&["other"], "model"),
        SessionModelSource::FetchManaged { model: "model" }
    ));
    assert_eq!(validated_session_effort(None, "high"), Some("high"));
    assert_eq!(validated_session_effort(Some(&["low"]), "high"), None);
}

#[test]
fn lifecycle_admission() {
    assert!(session_failure_capability(&[None, Some("sessionFailure")]));
    assert!(!session_failure_capability(&[Some("SessionFailure")]));
    assert!(matches!(
        session_start::<_, u8>(Ok(11)),
        SessionStart::Ready(11)
    ));
    assert!(matches!(
        session_start::<u8, _>(Err(7)),
        SessionStart::Refuse {
            error: 7,
            reset_initialization: true
        }
    ));
    assert!(matches!(
        session_refresh("thread", true),
        SessionRefresh::Mark("thread")
    ));
    assert!(matches!(
        session_refresh("thread", false),
        SessionRefresh::Clear("thread")
    ));
    assert_eq!(session_close_identity(Some("thread")), Ok("thread"));
    assert_eq!(
        session_close_identity(None),
        Err("session/close requires sessionId")
    );
    assert_eq!(session_generation_after_close(0), Some(1));
    assert_eq!(session_generation_after_close(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(session_generation_after_close(u64::MAX), None);
    assert!(wait_for_persist_flush(1));
    assert!(!wait_for_persist_flush(0));
    assert_eq!(session_list_title(Some(&7), Some(&11)), Some(&7));
    assert_eq!(session_list_title(None, Some(&11)), Some(&11));
}
