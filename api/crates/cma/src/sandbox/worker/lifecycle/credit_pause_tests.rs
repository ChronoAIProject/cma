use std::collections::VecDeque;
use std::sync::Mutex;

use layer2_core::ids::AgentCommandId;
use layer2_core::{AgentId, SandboxId};

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
enum CreditCall {
    Refresh,
    Interrupt(CreditStopTarget, u64),
    Pause(CreditStopTarget, u64, Vec<RecordedReceipt>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RecordedReceipt {
    agent: AgentId,
    birth: String,
    generation: u64,
    turn: u64,
    command: AgentCommandId,
}

struct Recorder {
    reads: Mutex<VecDeque<Option<(u64, u64)>>>,
    outcomes: Mutex<VecDeque<CreditInterruptProgress>>,
    calls: Mutex<Vec<CreditCall>>,
}

impl Recorder {
    fn new(
        reads: impl Into<VecDeque<Option<(u64, u64)>>>,
        outcomes: impl Into<VecDeque<CreditInterruptProgress>>,
    ) -> Self {
        Self {
            reads: Mutex::new(reads.into()),
            outcomes: Mutex::new(outcomes.into()),
            calls: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl CreditPausePort for Recorder {
    type Authority = (u64, u64);

    fn cause(&self, authority: Self::Authority) -> OwnerPauseCause<'_> {
        cma_core_store::credit_standing::owner_pause::credit_pause_cause(
            "fixture-payer",
            "fixture-service",
            authority.0,
            Some(authority.1),
        )
        .unwrap()
    }

    async fn refresh(&self) -> Result<Option<Self::Authority>, SandboxStoreError> {
        self.calls.lock().unwrap().push(CreditCall::Refresh);
        Ok(self.reads.lock().unwrap().pop_front().unwrap())
    }

    async fn interrupt(
        &self,
        target: &CreditStopTarget,
        authority: Self::Authority,
    ) -> Result<CreditInterruptProgress, SandboxStoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(CreditCall::Interrupt(target.clone(), authority.0));
        Ok(self.outcomes.lock().unwrap().pop_front().unwrap())
    }

    async fn pause(
        &self,
        target: &CreditStopTarget,
        authority: Self::Authority,
        settled: &[CreditInterruptReceipt],
    ) -> Result<CreditPauseProgress, SandboxStoreError> {
        self.calls.lock().unwrap().push(CreditCall::Pause(
            target.clone(),
            authority.0,
            settled
                .iter()
                .map(|receipt| RecordedReceipt {
                    agent: receipt.agent.clone(),
                    birth: receipt.agent_created_at.clone(),
                    generation: receipt.agent_runtime_generation,
                    turn: receipt.turn,
                    command: receipt.command.clone(),
                })
                .collect(),
        ));
        Ok(CreditPauseProgress::Admitted)
    }
}

fn target() -> CreditStopTarget {
    CreditStopTarget {
        sandbox: SandboxId("sbx_credit".into()),
        sandbox_created_at: "2026-12-31T06:00:00Z".into(),
        runtime_generation: 7,
        action: CreditStopAction::Pause,
    }
}

fn turn(agent: &str, sequence: u64) -> CreditStopAction {
    CreditStopAction::Interrupt {
        agent: AgentId(agent.into()),
        agent_created_at: "2026-12-31T06:00:01Z".into(),
        agent_runtime_generation: 11,
        turn: sequence,
    }
}

fn settled_turn(action: &CreditStopAction, command: &str) -> CreditInterruptProgress {
    let CreditStopAction::Interrupt {
        agent,
        agent_created_at,
        agent_runtime_generation,
        turn,
    } = action
    else {
        unreachable!("only a turn can have a targeted receipt");
    };
    CreditInterruptProgress::Settled(CreditInterruptReceipt {
        agent: agent.clone(),
        agent_created_at: agent_created_at.clone(),
        agent_runtime_generation: *agent_runtime_generation,
        turn: *turn,
        command: AgentCommandId(command.into()),
    })
}

#[tokio::test]
async fn credit_drain_refreshes_after_the_exact_original_turns_settle() {
    let target = target();
    let first = turn("agt_first", 9);
    let second = turn("agt_second", 23);
    let store = Recorder::new(
        [Some((17, 12)), Some((19, 12))],
        [
            settled_turn(&first, "cmd_first"),
            settled_turn(&second, "cmd_second"),
        ],
    );

    assert_eq!(
        drain_credit_turns(&store, &target, vec![first.clone(), second.clone()])
            .await
            .unwrap(),
        CreditPauseProgress::Admitted
    );
    assert_eq!(
        *store.calls.lock().unwrap(),
        [
            CreditCall::Refresh,
            CreditCall::Interrupt(
                CreditStopTarget {
                    action: first,
                    ..target.clone()
                },
                17
            ),
            CreditCall::Interrupt(
                CreditStopTarget {
                    action: second,
                    ..target.clone()
                },
                17
            ),
            CreditCall::Refresh,
            CreditCall::Pause(
                target,
                19,
                vec![
                    RecordedReceipt {
                        agent: AgentId("agt_first".into()),
                        birth: "2026-12-31T06:00:01Z".into(),
                        generation: 11,
                        turn: 9,
                        command: AgentCommandId("cmd_first".into()),
                    },
                    RecordedReceipt {
                        agent: AgentId("agt_second".into()),
                        birth: "2026-12-31T06:00:01Z".into(),
                        generation: 11,
                        turn: 23,
                        command: AgentCommandId("cmd_second".into()),
                    },
                ],
            ),
        ]
    );
}

#[tokio::test]
async fn credit_drain_preserves_pending_and_stops_on_changed_authority() {
    use CreditPauseProgress::{PendingDrain, StandingUnconfirmed, TargetChanged};

    let target = target();
    let first = turn("agt_first", 9);
    let second = turn("agt_second", 23);
    let first_call = CreditCall::Interrupt(
        CreditStopTarget {
            action: first.clone(),
            ..target.clone()
        },
        17,
    );
    let second_call = CreditCall::Interrupt(
        CreditStopTarget {
            action: second.clone(),
            ..target.clone()
        },
        17,
    );

    for (store, expected, calls) in [
        (
            Recorder::new([None], []),
            StandingUnconfirmed,
            vec![CreditCall::Refresh],
        ),
        (
            Recorder::new([Some((17, 12))], [CreditInterruptProgress::TargetChanged]),
            TargetChanged,
            vec![CreditCall::Refresh, first_call.clone()],
        ),
        (
            Recorder::new(
                [Some((17, 12))],
                [CreditInterruptProgress::StandingUnconfirmed],
            ),
            StandingUnconfirmed,
            vec![CreditCall::Refresh, first_call.clone()],
        ),
        (
            Recorder::new(
                [Some((17, 12))],
                [
                    CreditInterruptProgress::Pending,
                    settled_turn(&second, "cmd_second"),
                ],
            ),
            PendingDrain,
            vec![CreditCall::Refresh, first_call.clone(), second_call.clone()],
        ),
        (
            Recorder::new(
                [Some((17, 12))],
                [
                    settled_turn(&first, "cmd_first"),
                    CreditInterruptProgress::Pending,
                ],
            ),
            PendingDrain,
            vec![CreditCall::Refresh, first_call.clone(), second_call.clone()],
        ),
        (
            Recorder::new(
                [Some((17, 12)), None],
                [
                    settled_turn(&first, "cmd_first"),
                    settled_turn(&second, "cmd_second"),
                ],
            ),
            StandingUnconfirmed,
            vec![
                CreditCall::Refresh,
                first_call.clone(),
                second_call.clone(),
                CreditCall::Refresh,
            ],
        ),
        (
            Recorder::new(
                [Some((17, 12)), Some((19, 19))],
                [
                    settled_turn(&first, "cmd_first"),
                    settled_turn(&second, "cmd_second"),
                ],
            ),
            PendingDrain,
            vec![
                CreditCall::Refresh,
                first_call,
                second_call,
                CreditCall::Refresh,
            ],
        ),
    ] {
        assert_eq!(
            drain_credit_turns(&store, &target, vec![first.clone(), second.clone()])
                .await
                .unwrap(),
            expected
        );
        assert_eq!(*store.calls.lock().unwrap(), calls);
    }
}

#[tokio::test]
async fn credit_drain_without_current_turns_still_checks_standing_before_pause() {
    let target = target();
    let store = Recorder::new([Some((23, 12))], []);
    assert_eq!(
        drain_credit_turns(&store, &target, Vec::new())
            .await
            .unwrap(),
        CreditPauseProgress::Admitted
    );
    assert_eq!(
        *store.calls.lock().unwrap(),
        [
            CreditCall::Refresh,
            CreditCall::Pause(target, 23, Vec::new())
        ]
    );
}
