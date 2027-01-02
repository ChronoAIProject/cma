use super::{has_pending_delivery, TaskAcceptanceReason, TaskAcceptanceVerdict};
use cma_documents::deliverable_receipt::may_record_delivery;
use cma_documents::deliverable_reference::DeliverableStatus;

#[test]
fn retained_task_verdict_authorizes_only_pending_required_work() {
    use TaskAcceptanceReason::*;
    use TaskAcceptanceVerdict::*;

    assert!(!has_pending_delivery(InProgress));
    assert!(!has_pending_delivery(Succeeded));
    for (reason, pending) in [
        (RequiredStepsIncomplete, true),
        (RequiredDeliverablesMissing, true),
        (Interrupted, false),
        (ExecutionFailed, false),
        (HistoryIncomplete, false),
    ] {
        let needs_attention = has_pending_delivery(NeedsAttention(reason));
        assert_eq!(needs_attention, pending);
        assert_eq!(
            may_record_delivery(3, 3, needs_attention, DeliverableStatus::Ready),
            pending
        );
        assert!(!has_pending_delivery(Indeterminate(reason)));
    }
}

#[test]
fn task_binding_compares_every_retained_task_field() {
    use super::{
        AgentCommandId, BTreeMap, BTreeSet, DeliverableResource, TaskAcceptance, TaskRequirement,
        TaskRequirementEvidence, VerifiedDelivery,
    };

    let task = TaskAcceptance {
        version: 1,
        task_id: AgentCommandId("original".into()),
        turn_sequence: 3,
        verdict: TaskAcceptanceVerdict::NeedsAttention(TaskAcceptanceReason::RequiredStepsIncomplete),
        requirements: vec![
            TaskRequirement {
                id: "file".into(),
                required: true,
                evidence: TaskRequirementEvidence::Deliverable {
                    resource: DeliverableResource::LiveFile { path: "out/result.csv".into() },
                },
            },
            TaskRequirement {
                id: "report".into(),
                required: false,
                evidence: TaskRequirementEvidence::Deliverable {
                    resource: DeliverableResource::Document { id: "doc_fixture".into(), revision: 2 },
                },
            },
        ],
        completed_steps: BTreeSet::from(["plan".into()]),
        deliveries: BTreeMap::from([("file".into(), VerifiedDelivery {
            answer_id: "answer".into(),
            delivery_id: "delivery".into(),
            verified_at: "2026-09-05T00:00:00Z".into(),
        })]),
        history_incomplete: false,
    };
    assert!(TaskAcceptance::binding_matches(None, None));
    assert!(!TaskAcceptance::binding_matches(None, Some(&task)));
    assert!(!TaskAcceptance::binding_matches(Some(&task), None));
    assert!(TaskAcceptance::binding_matches(Some(&task), Some(&task.clone())));
    let changes: [fn(&mut TaskAcceptance); 19] = [
        |actual| actual.version += 1,
        |actual| actual.task_id = AgentCommandId("other".into()),
        |actual| actual.turn_sequence += 1,
        |actual| actual.verdict = TaskAcceptanceVerdict::Indeterminate(TaskAcceptanceReason::RequiredStepsIncomplete),
        |actual| actual.verdict = TaskAcceptanceVerdict::NeedsAttention(TaskAcceptanceReason::RequiredDeliverablesMissing),
        |actual| actual.requirements.swap(0, 1),
        |actual| actual.requirements[0].id.push('x'),
        |actual| actual.requirements[0].evidence = TaskRequirementEvidence::PlanStep {
            title: "out/result.csv".into(),
        },
        |actual| actual.requirements[0].evidence = TaskRequirementEvidence::Deliverable {
            resource: DeliverableResource::AgentArtifact { id: "out/result.csv".into() },
        },
        |actual| actual.requirements[0].evidence = TaskRequirementEvidence::Deliverable {
            resource: DeliverableResource::LiveFile { path: "out/results.csv".into() },
        },
        |actual| actual.completed_steps = BTreeSet::from(["next".into()]),
        |actual| {
            let record = actual.deliveries.remove("file").unwrap();
            actual.deliveries.insert("step".into(), record);
        },
        |actual| actual.requirements[1].required = true,
        |actual| if let TaskRequirementEvidence::Deliverable { resource: DeliverableResource::Document { revision, .. } } =
            &mut actual.requirements[1].evidence { *revision += 1; },
        |actual| { actual.completed_steps.insert("other".into()); },
        |actual| actual.deliveries.get_mut("file").unwrap().answer_id.push('x'),
        |actual| actual.deliveries.get_mut("file").unwrap().delivery_id.push('x'),
        |actual| actual.deliveries.get_mut("file").unwrap().verified_at.push('x'),
        |actual| actual.history_incomplete = true,
    ];
    for mutate in changes {
        let mut actual = task.clone();
        mutate(&mut actual);
        assert_ne!(task, actual);
        assert!(!TaskAcceptance::binding_matches(Some(&task), Some(&actual)));
    }

    let mut verdicts = vec![TaskAcceptanceVerdict::InProgress, TaskAcceptanceVerdict::Succeeded];
    for reason in [
        TaskAcceptanceReason::RequiredStepsIncomplete,
        TaskAcceptanceReason::RequiredDeliverablesMissing,
        TaskAcceptanceReason::Interrupted,
        TaskAcceptanceReason::ExecutionFailed,
        TaskAcceptanceReason::HistoryIncomplete,
    ] {
        verdicts.push(TaskAcceptanceVerdict::NeedsAttention(reason));
        verdicts.push(TaskAcceptanceVerdict::Indeterminate(reason));
    }
    for &left in &verdicts {
        for &right in &verdicts {
            let mut expected = task.clone();
            expected.verdict = left;
            let mut proposed = task.clone();
            proposed.verdict = right;
            assert_eq!(
                TaskAcceptance::binding_matches(Some(&expected), Some(&proposed)),
                expected == proposed
            );
        }
    }
}
