use super::agent_log::{entry, Entry};
use cma_conversation_domain::agent_log_event::AgentLogEvent;
use cma_conversation_domain::pending_approvals::PendingAgentApprovals;

fn request(sequence: u64, approval_id: &'static str) -> Entry {
    entry(sequence, AgentLogEvent::ApprovalRequested { approval_id })
}

fn resolve(sequence: u64, approval_id: &'static str) -> Entry {
    entry(sequence, AgentLogEvent::ApprovalResolved { approval_id })
}

fn replay(entries: &[Entry]) -> Vec<Entry> {
    let mut pending = PendingAgentApprovals::default();
    for entry in entries {
        pending.observe(entry);
    }
    pending.into_entries()
}

#[test]
fn approvals_wait_until_their_own_resolution_or_a_reset() {
    let entries = [
        request(1, "b"),
        request(2, "a"),
        request(3, "b"),
        resolve(4, "c"),
    ];
    assert_eq!(replay(&entries), [request(2, "a"), request(3, "b")]);
    for event in [
        AgentLogEvent::TurnStarted { turn_sequence: 5 },
        AgentLogEvent::TurnCompleted { turn_sequence: 1 },
        AgentLogEvent::TurnFailed { turn_sequence: 1 },
        AgentLogEvent::TurnInterrupted { turn_sequence: 1 },
        AgentLogEvent::Stopped,
        AgentLogEvent::Deleted,
    ] {
        let mut entries = entries.to_vec();
        entries.push(entry(5, event));
        assert_eq!(replay(&entries), []);
        entries.push(request(6, "d"));
        for start in 0..=4 {
            assert_eq!(
                PendingAgentApprovals::from_reset_suffix(&entries[start..]),
                Some(vec![request(6, "d")])
            );
        }
        assert_eq!(
            PendingAgentApprovals::from_reset_suffix(&entries[5..]),
            None
        );
    }
    for event in [
        AgentLogEvent::OwnerMessage,
        AgentLogEvent::AgentMessage,
        AgentLogEvent::ToolCallStarted,
        AgentLogEvent::ToolCallUpdated,
        AgentLogEvent::ToolOutputReported,
        AgentLogEvent::ConversationGap,
        AgentLogEvent::Other,
    ] {
        let entries = [request(1, "a"), entry(2, event)];
        assert_eq!(replay(&entries), [request(1, "a")]);
        assert_eq!(PendingAgentApprovals::from_reset_suffix(&entries), None);
    }
}
