use super::fixtures::{active_sandbox, ready_agent};
use super::*;
use layer2_core::sandbox::RecordedToolOutput;

fn publish(row: &mut Document, agent: &mut Agent, logs: Vec<AgentLogKind>) {
    let previous = agent.clone();
    agent.revision += 1;
    agent.conversation.last_seq += logs.len() as u64;
    let mut fields = Document::new();
    record(row, &previous, agent, &logs, &mut fields);
    row.extend(fields);
}

#[test]
fn presentation_ranges_require_contiguous_authority_and_actual_mode() {
    let mut agent = ready_agent(&active_sandbox("sbx_presentation"), "agt_presentation");
    agent.conversation.active_turn = Some(7);
    agent.conversation.runtime_generation = Some(2);
    let mut row = Document::new();
    let mode = |name: &str| AgentLogKind::ModeChanged { mode: name.into() };
    let output = || AgentLogKind::ToolOutputReported {
        call_id: "tool".into(),
        output: RecordedToolOutput {
            text: "stdout".into(),
            truncated: false,
        },
    };
    let public_floor = |row: &Document, agent: &Agent| {
        presentation_floor(row, agent, 7).filter(|from| *from < agent.revision)
    };
    publish(&mut row, &mut agent, vec![mode("one")]);
    assert_eq!(public_floor(&row, &agent), None);
    let original = agent.revision;
    publish(&mut row, &mut agent, vec![output(), mode("one")]);
    assert_eq!(public_floor(&row, &agent), Some(original));
    assert_eq!(
        floor(&row, &agent, 7),
        None,
        "legacy readers must not widen their original text-only range"
    );
    for boundary in [
        mode("two"),
        AgentLogKind::ApprovalRequested {
            approval_id: "confirm".into(),
            action: None,
            detail: None,
            runtime_locator: None,
        },
        AgentLogKind::OwnerMessage {
            content: "new intent".into(),
        },
    ] {
        publish(&mut row, &mut agent, vec![boundary]);
        assert_eq!(public_floor(&row, &agent), None);
        let boundary_revision = agent.revision;
        publish(&mut row, &mut agent, vec![output()]);
        assert_eq!(public_floor(&row, &agent), Some(boundary_revision));
    }
    let mut idle = agent.clone();
    idle.conversation.active_turn = None;
    publish(&mut row, &mut idle, vec![mode("idle-mode")]);
    let mut started = idle.clone();
    started.revision += 1;
    started.conversation.last_seq += 1;
    started.conversation.active_turn = Some(7);
    let mut fields = Document::new();
    record(
        &row,
        &idle,
        &started,
        &[AgentLogKind::TurnStarted {
            turn_sequence: 7,
            model: None,
            origin_key: None,
        }],
        &mut fields,
    );
    row.extend(fields);
    assert_eq!(public_floor(&row, &started), None);
    let observed = started.revision;
    publish(
        &mut row,
        &mut started,
        vec![
            AgentLogKind::AgentMessage {
                content: "progress".into(),
            },
            output(),
            mode("idle-mode"),
        ],
    );
    assert_eq!(public_floor(&row, &started), Some(observed));
    agent = started;
    let original_agent = agent.clone();
    agent.conversation.runtime_generation = Some(3);
    assert_eq!(public_floor(&row, &agent), None);
    agent = original_agent.clone();
    agent.conversation.active_turn = Some(8);
    assert_eq!(public_floor(&row, &agent), None);
    agent = original_agent.clone();
    agent.created_at = String::from("2030-01-01T00:00:00Z");
    assert_eq!(public_floor(&row, &agent), None);
    agent = original_agent;
    agent.revision += 1;
    assert_eq!(
        public_floor(&row, &agent),
        None,
        "a writer without a presentation record breaks continuity"
    );
}
