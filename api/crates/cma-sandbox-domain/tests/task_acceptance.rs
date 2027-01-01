//! What a task still has to show, and which verdict its evidence gives.
use cma_conversation_types::sandbox::answer_deliverables::DeliverableResource;
use cma_conversation_types::sandbox::task_acceptance::{
    TaskAcceptanceAction, TaskAcceptanceIntent, TaskRequirement, TaskRequirementEvidence,
};
use cma_sandbox_domain::agent_log_records::{AgentLogKind, AgentPlanStep};
use cma_sandbox_domain::task_acceptance_records::evidence::{
    bound_task, delivery_place, execution_step, is_open, is_same_receipt, step_is_completed,
    task_admitted, task_verdict, unconfirmed_output, BoundTask, Evidence, ExecutionStep, KeptTask,
    Reason, Receipt, Requirement, Standing, TaskRequest,
};
use cma_sandbox_domain::task_acceptance_records::{
    task_acceptance_eligible, task_request, TaskAcceptance, TaskAcceptanceReason,
    TaskAcceptanceVerdict, TaskDeliveryReading,
};
use cma_types::ids::AgentCommandId;
use serde_json::{json, Value};

const TURN: u64 = 4;
const REASONS: [(TaskAcceptanceReason, Reason, &str); 5] = [
    (
        TaskAcceptanceReason::RequiredStepsIncomplete,
        Reason::RequiredStepsIncomplete,
        "required_steps_incomplete",
    ),
    (
        TaskAcceptanceReason::RequiredDeliverablesMissing,
        Reason::RequiredDeliverablesMissing,
        "required_deliverables_missing",
    ),
    (
        TaskAcceptanceReason::Interrupted,
        Reason::Interrupted,
        "interrupted",
    ),
    (
        TaskAcceptanceReason::ExecutionFailed,
        Reason::ExecutionFailed,
        "execution_failed",
    ),
    (
        TaskAcceptanceReason::HistoryIncomplete,
        Reason::HistoryIncomplete,
        "history_incomplete",
    ),
];

fn standings() -> Vec<Standing> {
    let mut all = vec![Standing::InProgress, Standing::Succeeded];
    for (_, reason, _) in REASONS {
        all.push(Standing::NeedsAttention(reason));
        all.push(Standing::Indeterminate(reason));
    }
    all
}

fn file(path: &str) -> DeliverableResource {
    DeliverableResource::LiveFile { path: path.into() }
}

fn step(id: &str, required: bool, title: &str) -> TaskRequirement {
    let evidence = TaskRequirementEvidence::PlanStep {
        title: title.into(),
    };
    TaskRequirement {
        id: id.into(),
        required,
        evidence,
    }
}

fn delivery(id: &str, required: bool, resource: DeliverableResource) -> TaskRequirement {
    let evidence = TaskRequirementEvidence::Deliverable { resource };
    TaskRequirement {
        id: id.into(),
        required,
        evidence,
    }
}

fn entry(title: &str, status: &str) -> AgentPlanStep {
    AgentPlanStep {
        title: title.into(),
        status: status.into(),
    }
}

/// A stored task with these requirements, completed steps and deliveries.
fn task(
    standing: Standing,
    requirements: &[TaskRequirement],
    steps: &[&str],
    kept: &[&str],
) -> TaskAcceptance {
    let deliveries: serde_json::Map<String, Value> = kept
        .iter()
        .map(|id| {
            let receipt = json!({"answer_id": format!("answer-{id}"), "delivery_id": format!("delivery-{id}"), "verified_at": "earlier"});
            ((*id).to_owned(), receipt)
        })
        .collect();
    serde_json::from_value(json!({
        "version": 1, "task_id": "task", "turn_sequence": TURN,
        "verdict": TaskAcceptanceVerdict::from_standing(standing), "requirements": requirements,
        "completed_steps": steps, "deliveries": deliveries, "history_incomplete": false
    }))
    .unwrap()
}

fn declared(requirements: Vec<TaskRequirement>) -> TaskAcceptanceIntent {
    TaskAcceptanceIntent {
        version: 1,
        action: TaskAcceptanceAction::Declare { requirements },
    }
}

fn retry(task_id: &str, after_turn_sequence: u64) -> TaskAcceptanceIntent {
    let task_id = AgentCommandId(task_id.into());
    TaskAcceptanceIntent {
        version: 1,
        action: TaskAcceptanceAction::Retry {
            task_id,
            after_turn_sequence,
        },
    }
}

fn command() -> AgentCommandId {
    AgentCommandId("command".into())
}

#[test]
fn each_verdict_keeps_its_name() {
    let mut names = vec![
        (
            TaskAcceptanceVerdict::InProgress,
            Standing::InProgress,
            json!({"status": "in_progress"}),
        ),
        (
            TaskAcceptanceVerdict::Succeeded,
            Standing::Succeeded,
            json!({"status": "succeeded"}),
        ),
    ];
    for (stored, name, text) in REASONS {
        assert_eq!(
            (stored.name(), TaskAcceptanceReason::from_name(name)),
            (name, stored)
        );
        names.push((
            TaskAcceptanceVerdict::NeedsAttention(stored),
            Standing::NeedsAttention(name),
            json!({"status": "needs_attention", "reason": text}),
        ));
        names.push((
            TaskAcceptanceVerdict::Indeterminate(stored),
            Standing::Indeterminate(name),
            json!({"status": "indeterminate", "reason": text}),
        ));
    }
    for (stored, standing, text) in names {
        assert_eq!(
            (
                stored.standing(),
                TaskAcceptanceVerdict::from_standing(standing)
            ),
            (standing, stored)
        );
        assert_eq!(json!(stored), text);
    }
}

#[test]
fn each_intent_gives_its_own_request() {
    let requirements = vec![
        step("step", true, "title"),
        delivery("file", false, file("path")),
    ];
    let intent = declared(requirements.clone());
    assert!(
        matches!(task_request(&intent), TaskRequest::Declare { requirements: asked } if asked == requirements)
    );
    let intent = retry("task", 7);
    assert!(matches!(
        task_request(&intent),
        TaskRequest::Retry {
            task_id: "task",
            after: 7
        }
    ));
}

#[test]
fn a_retry_repeats_only_the_kept_task() {
    let new = declared(vec![]);
    assert!(task_acceptance_eligible(&new, None));
    assert!(!task_acceptance_eligible(&retry("task", TURN), None));
    for standing in standings() {
        let kept = task(standing, &[], &[], &[]);
        let done = standing == Standing::Succeeded;
        let open = standing == Standing::InProgress;
        assert_eq!(task_acceptance_eligible(&new, Some(&kept)), done);
        for (id, turn, own) in [
            ("task", TURN, true),
            ("other", TURN, false),
            ("task", TURN + 1, false),
            ("task", TURN - 1, false),
        ] {
            let admitted = own && !done && !open;
            assert_eq!(
                task_acceptance_eligible(&retry(id, turn), Some(&kept)),
                admitted
            );
            let facts = KeptTask {
                task_id: "task",
                turn: TURN,
                standing,
            };
            assert_eq!(
                task_admitted::<u8>(
                    TaskRequest::Retry {
                        task_id: id,
                        after: turn
                    },
                    Some(facts)
                ),
                admitted
            );
        }
    }
}

#[test]
fn a_retry_keeps_the_task_and_its_requirements() {
    let old = vec![step("step", true, "title")];
    let new = vec![delivery("file", true, file("path"))];
    let same = |intent: &TaskAcceptanceIntent| Ok(intent.clone());
    let kept = task(
        Standing::NeedsAttention(Reason::Interrupted),
        &old,
        &["step"],
        &["step"],
    );
    let started = |id: &str, requirements: &[TaskRequirement]| {
        json!({
            "version": 1, "task_id": id, "turn_sequence": 9, "verdict": {"status": "in_progress"},
            "requirements": requirements, "completed_steps": [], "deliveries": {}, "history_incomplete": false
        })
    };
    let bind = |previous, intent: &TaskAcceptanceIntent| {
        TaskAcceptance::bind(previous, intent, &command(), 9, "conflict", same)
    };
    assert_eq!(
        json!(bind(None, &declared(new.clone())).unwrap()),
        started("command", &new)
    );
    assert_eq!(
        json!(bind(Some(&kept), &retry("task", TURN)).unwrap()),
        started("task", &old)
    );
    // The canonical form decides what is stored, and the intent keeps its version.
    let mut second = declared(vec![]);
    second.version = 2;
    let swapped = |_: &TaskAcceptanceIntent| Ok::<_, &str>(declared(new.clone()));
    let bound = TaskAcceptance::bind(None, &second, &command(), 9, "conflict", swapped).unwrap();
    assert_eq!(
        (
            json!(bound)["version"].clone(),
            json!(bound)["requirements"].clone()
        ),
        (json!(2), json!(new))
    );
    let turned = |_: &TaskAcceptanceIntent| Ok(retry("task", TURN));
    assert_eq!(
        TaskAcceptance::bind(None, &second, &command(), 9, "conflict", turned),
        Err("conflict")
    );
    let unread =
        |_: &TaskAcceptanceIntent| -> Result<_, &str> { panic!("a refused intent is not read") };
    assert_eq!(
        TaskAcceptance::bind(Some(&kept), &second, &command(), 9, "conflict", unread),
        Err("conflict")
    );
    let broken = |_: &TaskAcceptanceIntent| Err("broken");
    assert_eq!(
        TaskAcceptance::bind(None, &second, &command(), 9, "conflict", broken),
        Err("broken")
    );
    let kept = BoundTask {
        task_id: &1,
        requirements: &[2, 3][..],
    };
    let request = TaskRequest::Retry {
        task_id: "task",
        after: 0,
    };
    assert_eq!(bound_task(request, &4, Some(kept)), Some(kept));
}

#[test]
fn each_log_entry_has_its_step() {
    let logs = |own: u64| -> Vec<(AgentLogKind, ExecutionStep<'static>, bool)> {
        let failure = json!({"class": "class", "detail": "detail"});
        let read = |value: Value| serde_json::from_value::<AgentLogKind>(value).unwrap();
        let end = |failure| ExecutionStep::Conclude { turn: own, failure };
        vec![
            (
                AgentLogKind::PlanSet { entries: vec![] },
                ExecutionStep::Plan(&[]),
                true,
            ),
            (
                AgentLogKind::ConversationGap { frames: 1 },
                ExecutionStep::Gap,
                true,
            ),
            (
                AgentLogKind::TurnCompleted { turn_sequence: own },
                end(None),
                false,
            ),
            (
                AgentLogKind::TurnInterrupted { turn_sequence: own },
                end(Some(Reason::Interrupted)),
                false,
            ),
            (
                read(json!({"type": "turn_failed", "turn_sequence": own, "failure": failure})),
                end(Some(Reason::ExecutionFailed)),
                false,
            ),
            (
                AgentLogKind::ModeChanged {
                    mode: "mode".into(),
                },
                ExecutionStep::Nothing,
                false,
            ),
        ]
    };
    for turn in [TURN, TURN + 1] {
        for (log, expected, only_active) in logs(turn) {
            for active in [None, Some(TURN), Some(TURN + 1)] {
                let counts = !only_active || active == Some(TURN);
                let expected = if counts {
                    expected
                } else {
                    ExecutionStep::Nothing
                };
                assert_eq!(execution_step(active, TURN, &log), expected);
            }
        }
    }
    let requirements = [step("step", true, "title")];
    let entries = vec![entry("title", "completed")];
    let mut kept = task(Standing::InProgress, &requirements, &[], &[]);
    let plan = AgentLogKind::PlanSet { entries };
    let end = AgentLogKind::TurnCompleted {
        turn_sequence: TURN,
    };
    let mut late = kept.clone();
    kept.observe_execution(Some(TURN), &[plan.clone(), end.clone()]);
    assert_eq!(
        kept,
        task(Standing::Succeeded, &requirements, &["step"], &[])
    );
    late.observe_execution(Some(TURN), &[end, plan]);
    assert_eq!(
        late,
        task(
            Standing::NeedsAttention(Reason::RequiredStepsIncomplete),
            &requirements,
            &[],
            &[]
        )
    );
}

#[test]
fn only_a_task_in_progress_changes() {
    let requirements = [step("step", true, "title")];
    let plan = [entry("title", "completed")];
    for standing in standings() {
        for turn in [TURN - 1, TURN, TURN + 1] {
            let open = turn == TURN && standing == Standing::InProgress;
            assert_eq!(is_open(TURN, turn, standing), open);
            let kept = task(standing, &requirements, &[], &[]);
            let (mut read, mut gap, mut ended) = (kept.clone(), kept.clone(), kept.clone());
            read.observe_plan(turn, &plan);
            gap.observe_gap(turn);
            ended.conclude(turn, Some(TaskAcceptanceReason::Interrupted));
            if open {
                assert_eq!(read, task(standing, &requirements, &["step"], &[]));
                let mut noted = json!(kept);
                noted["history_incomplete"] = json!(true);
                assert_eq!(json!(gap), noted);
                assert_eq!(
                    ended,
                    task(
                        Standing::NeedsAttention(Reason::Interrupted),
                        &requirements,
                        &[],
                        &[]
                    )
                );
            } else {
                assert_eq!((&read, &gap, &ended), (&kept, &kept, &kept));
            }
        }
    }
}

#[test]
fn a_step_needs_one_completed_entry() {
    let done = entry("title", "completed");
    let open = entry("title", "pending");
    let other = entry("other", "completed");
    let plans = [
        (vec![], false),
        (vec![done.clone()], true),
        (vec![other.clone(), done.clone(), other.clone()], true),
        (vec![open.clone()], false),
        (vec![other], false),
        (vec![done.clone(), done.clone()], false),
        (vec![done.clone(), open.clone()], false),
        (vec![open, done], false),
        (vec![entry("title", "Completed")], false),
    ];
    let requirements = [
        step("step", false, "title"),
        delivery("title", true, file("title")),
    ];
    for (plan, completed) in plans {
        assert_eq!(
            step_is_completed::<u8>(Evidence::PlanStep { title: "title" }, &plan),
            completed
        );
        assert!(!step_is_completed(
            Evidence::Deliverable { resource: &0 },
            &plan
        ));
        let mut kept = task(Standing::InProgress, &requirements, &["step", "older"], &[]);
        kept.observe_plan(TURN, &plan);
        let steps: &[&str] = if completed { &["step"] } else { &[] };
        assert_eq!(kept, task(Standing::InProgress, &requirements, steps, &[]));
    }
}

#[test]
fn each_requirement_gives_what_is_kept_for_it() {
    let path = file("path");
    let requirements = [
        step("a", true, "title"),
        delivery("b", false, path.clone()),
        step("c", false, "other"),
    ];
    let kept = task(
        Standing::InProgress,
        &requirements,
        &["a", "b"],
        &["b", "c"],
    );
    let title = |title| Evidence::PlanStep { title };
    let expected = vec![
        Requirement {
            required: true,
            evidence: title("title"),
            completed: true,
            delivered: false,
        },
        Requirement {
            required: false,
            evidence: Evidence::Deliverable { resource: &path },
            completed: true,
            delivered: true,
        },
        Requirement {
            required: false,
            evidence: title("other"),
            completed: false,
            delivered: true,
        },
    ];
    assert_eq!(kept.evidence(), expected);
}

#[test]
fn a_verdict_names_the_first_thing_that_is_missing() {
    let steps_missing = Standing::NeedsAttention(Reason::RequiredStepsIncomplete);
    let files_missing = Standing::NeedsAttention(Reason::RequiredDeliverablesMissing);
    let requirements = [
        delivery("file", true, file("path")),
        step("step", true, "title"),
        step("free", false, "x"),
        delivery("extra", false, file("y")),
    ];
    for (steps, files, expected) in [
        (&["step"][..], &["file"][..], Standing::Succeeded),
        (&[], &[], steps_missing),
        (&[], &["file", "step"], steps_missing),
        (&["step", "file"], &[], files_missing),
    ] {
        let mut kept = task(Standing::InProgress, &requirements, steps, files);
        assert_eq!(task_verdict(None, false, &kept.evidence()), expected);
        assert_eq!(
            task_verdict(None, true, &kept.evidence()),
            Standing::Indeterminate(Reason::HistoryIncomplete)
        );
        for (_, reason, _) in REASONS {
            for gap in [false, true] {
                assert_eq!(
                    task_verdict(Some(reason), gap, &kept.evidence()),
                    Standing::NeedsAttention(reason)
                );
            }
        }
        let mut unclear = kept.clone();
        kept.conclude(TURN, None);
        assert_eq!(kept, task(expected, &requirements, steps, files));
        unclear.observe_gap(TURN);
        unclear.conclude(TURN, None);
        assert_eq!(
            unclear.verdict.standing(),
            Standing::Indeterminate(Reason::HistoryIncomplete)
        );
    }
}

fn reading<'a>(turn_sequence: u64, resource: &'a DeliverableResource) -> TaskDeliveryReading<'a> {
    TaskDeliveryReading {
        turn_sequence,
        answer_id: "answer-new",
        delivery_id: "delivery-new",
        resource,
    }
}

#[test]
fn a_delivery_goes_to_the_first_requirement_of_its_resource() {
    let path = file("path");
    let missing = Standing::NeedsAttention(Reason::RequiredDeliverablesMissing);
    let requirements = [
        delivery("free", false, path.clone()),
        delivery(
            "other",
            true,
            DeliverableResource::Document {
                id: "path".into(),
                revision: 1,
            },
        ),
        delivery("first", true, path.clone()),
        delivery("second", true, path.clone()),
    ];
    for standing in standings() {
        for turn in [TURN, TURN + 1] {
            let awaited = turn == TURN
                && (standing == missing
                    || standing == Standing::NeedsAttention(Reason::RequiredStepsIncomplete));
            let before = task(standing, &requirements, &[], &["other"]);
            let mut after = before.clone();
            assert_eq!(after.record_delivery(&reading(turn, &path), "now"), awaited);
            if awaited {
                let mut expected = json!(before);
                expected["deliveries"]["first"] = json!({"answer_id": "answer-new", "delivery_id": "delivery-new", "verified_at": "now"});
                expected["verdict"] = json!(TaskAcceptanceVerdict::from_standing(missing));
                assert_eq!(json!(after), expected);
                // The first requirement has its delivery now. The second one gets none.
                assert!(!after.record_delivery(&reading(turn, &path), "later"));
                assert_eq!(json!(after), expected);
            } else {
                assert_eq!(after, before);
            }
        }
    }
    for resource in [
        file("other"),
        DeliverableResource::Document {
            id: "path".into(),
            revision: 2,
        },
        DeliverableResource::AgentArtifact { id: "path".into() },
    ] {
        let mut kept = task(missing, &requirements, &[], &[]);
        assert!(!kept.record_delivery(&reading(TURN, &resource), "now"));
    }
    let only = [delivery("first", true, path.clone())];
    let mut last = task(missing, &only, &[], &[]);
    assert!(last.record_delivery(&reading(TURN, &path), "now"));
    assert_eq!(last.verdict, TaskAcceptanceVerdict::Succeeded);
    let item = Requirement {
        required: true,
        evidence: Evidence::Deliverable { resource: &0 },
        completed: false,
        delivered: false,
    };
    assert_eq!(
        delivery_place(TURN, TURN, missing, &[(item, false), (item, true)]),
        Some(1)
    );
}

#[test]
fn a_receipt_confirms_only_its_own_delivery() {
    let path = file("path");
    let kept = task(Standing::Succeeded, &[], &[], &["a", "b"]);
    for turn in [TURN, TURN + 1] {
        for answer_id in ["answer-a", "answer-b", "other"] {
            for delivery_id in ["delivery-a", "delivery-b", "other"] {
                let read = TaskDeliveryReading {
                    turn_sequence: turn,
                    answer_id,
                    delivery_id,
                    resource: &path,
                };
                let own = turn == TURN
                    && matches!(
                        (answer_id, delivery_id),
                        ("answer-a", "delivery-a") | ("answer-b", "delivery-b")
                    );
                assert_eq!(kept.has_delivery_receipt(&read), own);
                let first = Receipt {
                    answer_id: "answer-a",
                    delivery_id: "delivery-a",
                };
                let same = turn == TURN && answer_id == "answer-a" && delivery_id == "delivery-a";
                assert_eq!(
                    is_same_receipt(
                        TURN,
                        turn,
                        first,
                        Receipt {
                            answer_id,
                            delivery_id
                        }
                    ),
                    same
                );
            }
        }
    }
}

#[test]
fn a_summary_lists_what_is_unconfirmed() {
    let requirements = [
        delivery("b", true, file("second")),
        step("step", true, "title"),
        delivery("free", false, file("free")),
        delivery("kept", true, file("kept")),
        delivery("a", true, file("first")),
    ];
    let kept = task(
        Standing::Indeterminate(Reason::HistoryIncomplete),
        &requirements,
        &[],
        &["kept"],
    );
    let summary = kept.summary();
    assert_eq!(summary.unconfirmed_outputs, [file("second"), file("first")]);
    assert_eq!(
        (summary.task_id, summary.turn_sequence, summary.verdict),
        (kept.task_id.clone(), TURN, kept.verdict)
    );
    let resources = kept
        .evidence()
        .into_iter()
        .map(unconfirmed_output)
        .collect::<Vec<_>>();
    assert_eq!(
        resources,
        [
            Some(&file("second")),
            None,
            None,
            None,
            Some(&file("first"))
        ]
    );
}
