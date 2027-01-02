use cma_operation_runner::fenced_timeout::restart_predecessor_rules::{
    restart_predecessor, AcceptedStopPredecessor, PredecessorTimes, RestartPredecessorStep,
    SavedStopPredecessor,
};

#[test]
fn requires_exact_stop_and_ordered_timestamps() {
    use RestartPredecessorStep::{Confirmed, ReadTimes, Refuse};
    let accepted = AcceptedStopPredecessor {
        revision: 20,
        conversation: "conversation",
        generation: 5,
        incarnation: 7,
        agent: "agent",
        operation: "stop",
        evidence_agent: "agent",
        evidence_operation: "stop",
        evidence: &9u8,
    };
    let mut saved = SavedStopPredecessor {
        revision: 20,
        conversation: "conversation",
        generation: 5,
        closed_incarnation: 6,
        restart_incarnation: 7,
        close_operation: None,
        close_digest: None,
        evidence: Some(&9u8),
        command_operation: Some("stop"),
        stopped_at: Some("the original time"),
    };
    assert!(matches!(
        restart_predecessor(&accepted, None, None, u8::eq),
        Refuse
    ));
    assert!(matches!(
        restart_predecessor(&accepted, Some(&saved), None, u8::eq),
        ReadTimes("the original time")
    ));
    for (stopped, completed, accepted_at) in [
        (Some(7), Some(8), Some(9)),
        (Some(8), Some(7), Some(7)),
        (None, Some(7), Some(7)),
    ] {
        let times = PredecessorTimes {
            stopped,
            completed,
            accepted: accepted_at,
        };
        assert!(matches!(
            restart_predecessor(&accepted, Some(&saved), Some(times), u8::eq),
            Refuse
        ));
    }
    let equal = PredecessorTimes {
        stopped: Some(7),
        completed: Some(7),
        accepted: Some(7),
    };
    assert!(matches!(
        restart_predecessor(&accepted, Some(&saved), Some(equal), u8::eq),
        Confirmed
    ));
    saved.evidence = Some(&8);
    assert!(matches!(
        restart_predecessor(&accepted, Some(&saved), None, u8::eq),
        Refuse
    ));
    saved.revision = -1;
    assert!(matches!(
        restart_predecessor(&accepted, Some(&saved), None, |_, _| panic!(
            "evidence read preceded identity"
        )),
        Refuse
    ));
}
