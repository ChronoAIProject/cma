use cma_sandbox_domain::rotation_agent_roster::{RotationAgent, rotation_agent_roster};

#[test]
fn rotation_roster_requires_original_order_lineage_and_unique_conversations() {
    let first = RotationAgent {
        agent: "agt_a",
        workspace: "wks",
        worktree: "wkt_a",
        conversation: "conversation-two",
    };
    let second = RotationAgent {
        agent: "agt_b",
        worktree: "wkt_b",
        conversation: "conversation-one",
        ..first
    };
    let third = RotationAgent {
        agent: "agt_c",
        worktree: "wkt_c",
        conversation: "conversation-three",
        ..first
    };
    assert!(rotation_agent_roster(&[]));
    assert!(rotation_agent_roster(&[first, second, third]));
    assert!(!rotation_agent_roster(&[second, first]));
    assert!(!rotation_agent_roster(&[first, first]));
    assert!(!rotation_agent_roster(&[
        first,
        second,
        RotationAgent {
            conversation: first.conversation,
            ..third
        },
    ]));
    assert!(!rotation_agent_roster(&[RotationAgent {
        workspace: "\u{2003}",
        ..first
    }]));
    assert!(!rotation_agent_roster(&[RotationAgent {
        worktree: "",
        ..first
    }]));
    let bound = "é".repeat(256);
    assert!(rotation_agent_roster(&[RotationAgent {
        conversation: &bound,
        ..first
    }]));
    let past = bound + "x";
    assert!(!rotation_agent_roster(&[RotationAgent {
        conversation: &past,
        ..first
    }]));
}
