use cmaeg_delivery::custom::*;
use serde_json::json;

fn identity() -> EventIdentity<'static> {
    EventIdentity {
        event_id: "event-1",
        conversation_id: "conversation-1",
    }
}

#[test]
fn absent_data_fields_are_explicit_nulls() {
    assert_eq!(
        data(identity(), None, None, None),
        json!({
            "event_id":"event-1", "conversation_id":"conversation-1", "text":null, "message":null, "error":null,
        })
    );
    let message = json!({"text":"hello", "blocks":[]});
    let error = json!({"code":"provider_unavailable", "status":502});
    assert_eq!(
        data(
            identity(),
            Some(""),
            Some(message.clone()),
            Some(error.clone())
        ),
        json!({
            "event_id":"event-1", "conversation_id":"conversation-1", "text":"", "message":message, "error":error,
        })
    );
}

#[test]
fn effect_frames_and_webhook_names_preserve_the_wire_contract() {
    let delta = frame(identity(), Effect::Delta("hello"));
    assert_eq!(delta.name, "cmaeg.text.delta");
    assert_eq!(
        delta.data,
        json!({"event_id":"event-1", "conversation_id":"conversation-1", "text":"hello"})
    );
    assert!(!delta.terminal);
    let message = json!({"text":"hello", "blocks":[]});
    let output = frame(
        identity(),
        Effect::Message {
            text: "hello",
            message: message.clone(),
        },
    );
    assert_eq!(output.name, "cmaeg.message");
    assert_eq!(
        output.data,
        data(identity(), Some("hello"), Some(message), None)
    );
    assert!(!output.terminal);
    for final_text in [None, Some(""), Some("done")] {
        let output = frame(identity(), Effect::Completed(final_text));
        assert_eq!(output.name, "cmaeg.completed");
        assert_eq!(output.data, data(identity(), final_text, None, None));
        assert!(output.terminal);
    }
    let problem = json!({"code":"provider_unavailable", "status":502, "detail":"provider turn did not complete"});
    let output = frame(
        identity(),
        Effect::Failed {
            problem: problem.clone(),
        },
    );
    assert_eq!(output.name, "cmaeg.failed");
    assert_eq!(output.data, data(identity(), None, None, Some(problem)));
    assert!(output.terminal);
    for (kind, name, terminal) in [
        (EffectKind::Delta, None, false),
        (EffectKind::Message, Some("cmaeg.response.message"), false),
        (
            EffectKind::Completed,
            Some("cmaeg.response.completed"),
            true,
        ),
        (EffectKind::Failed, Some("cmaeg.response.failed"), true),
    ] {
        assert_eq!(kind.webhook_name(), name);
        assert_eq!(kind.terminal(), terminal);
    }
}

#[test]
fn media_decoration_is_nonterminal_and_keeps_original_data_available() {
    for (effect, name, terminal) in [
        (Effect::Delta("a"), "cmaeg.text.delta", false),
        (
            Effect::Message {
                text: "b",
                message: json!({"text":"b"}),
            },
            "cmaeg.message",
            false,
        ),
        (
            Effect::Completed(Some("done")),
            "cmaeg.response.completed",
            true,
        ),
        (
            Effect::Failed {
                problem: json!({"status":502}),
            },
            "cmaeg.response.failed",
            true,
        ),
    ] {
        let original = frame(identity(), effect);
        assert_eq!(original.terminal, terminal);
        let retained = original.data.clone();
        let response = response_frame(original, "response-1", "/media");
        assert_eq!(response.name, name);
        assert!(!response.terminal);
        let mut expected = retained.clone();
        expected["response_id"] = "response-1".into();
        expected["media_pending"] = true.into();
        expected["media_responses_url"] = "/media".into();
        assert_eq!(response.data, expected);
        assert!(retained.get("media_pending").is_none());
        for failed in [false, true] {
            let completed = media_completion(retained.clone(), failed);
            let mut expected = retained.clone();
            expected["media_complete"] = (!failed).into();
            expected["status"] = if failed { "incomplete" } else { "completed" }.into();
            assert_eq!(completed.data, expected);
            assert_eq!(
                completed.name,
                if failed {
                    "cmaeg.failed"
                } else {
                    "cmaeg.completed"
                }
            );
            assert!(completed.terminal);
        }
    }
}

#[test]
fn media_paths_keep_url_segment_encoding_including_skipped_dot_segments() {
    for (channel, event, expected) in [
        (
            "channel-1",
            "event-1",
            "/v1/channels/channel-1/events/event-1/media-responses",
        ),
        (
            "a/b",
            "c%d",
            "/v1/channels/a%2Fb/events/c%25d/media-responses",
        ),
        (
            "a b",
            "雪",
            "/v1/channels/a%20b/events/%E9%9B%AA/media-responses",
        ),
        (
            "?x=1#tag",
            "a&b",
            "/v1/channels/%3Fx=1%23tag/events/a&b/media-responses",
        ),
        (".", "..", "/v1/channels/events/media-responses"),
        (
            "%2e",
            "...",
            "/v1/channels/%252e/events/.../media-responses",
        ),
        ("", "", "/v1/channels//events//media-responses"),
    ] {
        assert_eq!(media_responses_path(channel, event), expected);
    }
}
