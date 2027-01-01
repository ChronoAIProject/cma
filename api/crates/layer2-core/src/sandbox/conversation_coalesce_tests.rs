use super::*;
use crate::sandbox::conversation_recorder::live_budget::requested_bytes;

#[test]
fn quiet_output_policy_preserves_valid_limits_and_refuses_outside_them() {
    for (age_ns, frames) in [(1_000_000, 1), (1_000_001, 32), (1_000_000_000, 128)] {
        let age = Duration::from_nanos(age_ns);
        let policy = AgentOutputCoalescePolicy::new(age, frames).unwrap();
        assert_eq!((policy.max_age, policy.max_frames), (age, frames));
    }
    for (age, frames) in [
        (Duration::from_nanos(999_999), 1),
        (Duration::from_nanos(1_000_000_001), 128),
        (Duration::from_millis(500), 0),
        (Duration::from_millis(500), 129),
        (Duration::MAX, 1),
    ] {
        assert_eq!(
            AgentOutputCoalescePolicy::new(age, frames).unwrap_err(),
            AgentConversationError::InvalidState(
                "quiet output bounds require 1..=1000 milliseconds and 1..=128 frames",
            ),
        );
    }
}

#[tokio::test(start_paused = true)]
async fn quiet_threshold_refusal_preserves_both_assemblies_without_allocating() {
    let id = AgentId("agent".into());
    let max_age = Duration::from_millis(10);
    let source = RuntimeOutputSource {
        stream_id: "stream".into(),
        cursor: 1,
        native_conversation_id: "conversation".into(),
        payload_sha256: "a".repeat(64),
    };
    for (max_frames, has_buffer, at_deadline) in [
        (1, false, false),
        (2, true, false),
        (3, true, true),
        (3, false, true),
    ] {
        let policy = AgentOutputCoalescePolicy::new(max_age, max_frames).unwrap();
        let mut empty = AgentMessageAssembly::default();
        let mut previous = accepted(AgentMessageAssembly::default(), &mut empty, None, true);
        if has_buffer {
            let mut buffered = AgentMessageAssembly::default();
            assert!(buffered.retain_quiet(&mut previous, &id, &source, 1, policy));
            previous = buffered;
        }
        if at_deadline {
            tokio::time::advance(max_age).await;
        }
        let mut next = accepted(AgentMessageAssembly::default(), &mut empty, None, true);
        let previous_before = previous.clone();
        let next_before = next.clone();
        let previous_state = previous.output_state.as_deref().map(std::ptr::from_ref);
        let next_state = next.output_state.as_deref().map(std::ptr::from_ref);
        let (bytes, retained) =
            requested_bytes(|| next.retain_quiet(&mut previous, &id, &source, 1, policy));
        assert!(!retained, "frames={max_frames} deadline={at_deadline}");
        assert_eq!(bytes, 0, "frames={max_frames} deadline={at_deadline}");
        assert_eq!(previous, previous_before);
        assert_eq!(next, next_before);
        assert_eq!(
            previous.output_state.as_deref().map(std::ptr::from_ref),
            previous_state
        );
        assert_eq!(
            next.output_state.as_deref().map(std::ptr::from_ref),
            next_state
        );
    }
}
