verus! {

use crate::rules::direct_subject_result;

pub open spec fn planned_notice(trigger: AutomaticTrigger<'_>) -> Option<AutomaticNotice<'_>> {
    match trigger {
        AutomaticTrigger::SandboxPaused { sandbox, operation, origin } => match origin {
            PauseOrigin::Inactivity | PauseOrigin::Credit => Some(AutomaticNotice {
                cause: AutomaticCause::Pause { sandbox, operation },
                destination: AutomaticDestination::Sandbox(sandbox),
                kind: AutomaticKind::SandboxPaused,
                action: if origin == PauseOrigin::Inactivity { AutomaticAction::Resume } else { AutomaticAction::AddCredit },
            }),
            PauseOrigin::Manual | PauseOrigin::Other => None,
        },
        AutomaticTrigger::PauseReminder { sandbox, cycle, number } => Some(AutomaticNotice {
            cause: AutomaticCause::Reminder { sandbox, cycle, number },
            destination: AutomaticDestination::Sandbox(sandbox),
            kind: if number == ReminderNumber::First { AutomaticKind::FirstReminder } else { AutomaticKind::SecondReminder },
            action: AutomaticAction::Resume,
        }),
        AutomaticTrigger::AgentApproval { agent, request } => Some(AutomaticNotice {
            cause: AutomaticCause::Approval { agent, request },
            destination: AutomaticDestination::Agent(agent),
            kind: AutomaticKind::AgentApprovalNeeded,
            action: AutomaticAction::ReviewApproval,
        }),
        AutomaticTrigger::RuntimeUpdateFinished { sandbox, operation } => Some(AutomaticNotice {
            cause: AutomaticCause::RuntimeUpdate { sandbox, operation },
            destination: AutomaticDestination::Sandbox(sandbox),
            kind: AutomaticKind::RuntimeUpdateFinished,
            action: AutomaticAction::OpenUpdatedSandbox,
        }),
        AutomaticTrigger::RuntimeUpdateFailed { sandbox, operation } => Some(AutomaticNotice {
            cause: AutomaticCause::RuntimeUpdate { sandbox, operation },
            destination: AutomaticDestination::Sandbox(sandbox),
            kind: AutomaticKind::RuntimeUpdateFailed,
            action: AutomaticAction::ReviewFailedUpdate,
        }),
        AutomaticTrigger::CreditUsedUp { issuer, service, episode } => Some(AutomaticNotice {
            cause: AutomaticCause::ExhaustedCredit { issuer, service, episode },
            destination: AutomaticDestination::Usage,
            kind: AutomaticKind::CreditUsedUp,
            action: AutomaticAction::AddCredit,
        }),
    }
}

pub open spec fn automatic_notice_result(trigger: AutomaticTrigger<'_>, result: Option<AutomaticNotice<'_>>) -> bool {
    result == planned_notice(trigger)
}

pub open spec fn same_automatic_cause(expected: AutomaticCause<'_>, observed: AutomaticCause<'_>) -> bool {
    match (expected, observed) {
        (AutomaticCause::Pause { sandbox, operation }, AutomaticCause::Pause { sandbox: id, operation: key }) => sandbox@ == id@ && operation@ == key@,
        (AutomaticCause::Reminder { sandbox, cycle, number }, AutomaticCause::Reminder { sandbox: id, cycle: seq, number: ordinal }) => sandbox@ == id@ && cycle == seq && number == ordinal,
        (AutomaticCause::Approval { agent, request }, AutomaticCause::Approval { agent: id, request: key }) => agent@ == id@ && request@ == key@,
        (AutomaticCause::RuntimeUpdate { sandbox, operation }, AutomaticCause::RuntimeUpdate { sandbox: id, operation: key }) => sandbox@ == id@ && operation@ == key@,
        (AutomaticCause::ExhaustedCredit { issuer, service, episode }, AutomaticCause::ExhaustedCredit { issuer: authority, service: observed_service, episode: key }) => issuer@ == authority@ && service@ == observed_service@ && episode@ == key@,
        _ => false,
    }
}

pub open spec fn credit_notice_identities_result(issuer: &str, service: &str, result: bool) -> bool {
    result == (1 <= vstd::utf8::encode_utf8(issuer@).len() <= 256
        && 1 <= vstd::utf8::encode_utf8(service@).len() <= 256)
}

pub open spec fn valid_automatic_cause(cause: AutomaticCause<'_>) -> bool {
    match cause {
        AutomaticCause::Reminder { sandbox, .. } =>
            direct_subject_result(sandbox, true),
        AutomaticCause::Approval { agent, request } =>
            direct_subject_result(agent, true) && direct_subject_result(request, true),
        AutomaticCause::Pause { sandbox, operation } | AutomaticCause::RuntimeUpdate { sandbox, operation } =>
            direct_subject_result(sandbox, true) && direct_subject_result(operation, true),
        AutomaticCause::ExhaustedCredit { issuer, service, episode } =>
            credit_notice_identities_result(issuer, service, true) && direct_subject_result(episode, true),
    }
}

pub open spec fn automatic_recipient_result(
    owner: &str, trigger: AutomaticTrigger<'_>, evidence: Option<AvailableAction<'_>>,
    result: Option<(&str, AutomaticNotice<'_>)>,
) -> bool {
    match (planned_notice(trigger), evidence) {
        (Some(notice), Some(observed)) => {
            let actionable = direct_subject_result(owner, true) && owner@ == observed.subject@
                && valid_automatic_cause(notice.cause)
                && same_automatic_cause(notice.cause, observed.cause) && notice.action == observed.action;
            &&& (result is Some) == actionable
            &&& (result is Some ==> result->Some_0.0@ == owner@ && result->Some_0.1 == notice)
        },
        _ => result is None,
    }
}

pub open spec fn automatic_upsert_result(
    owner: &str, trigger: AutomaticTrigger<'_>, evidence: Option<AvailableAction<'_>>,
    result: Option<AutomaticUpsert<'_>>,
) -> bool {
    match result {
        None => automatic_recipient_result(owner, trigger, evidence, None),
        Some(write) => match planned_notice(trigger) {
            None => false,
            Some(notice) => {
                let kind = match notice.kind {
                    AutomaticKind::SandboxPaused => "sandbox_paused",
                    AutomaticKind::FirstReminder => "sandbox_pause_reminder_first",
                    AutomaticKind::SecondReminder => "sandbox_pause_reminder_second",
                    AutomaticKind::AgentApprovalNeeded => "agent_approval_needed",
                    AutomaticKind::RuntimeUpdateFinished => "sandbox_runtime_update_finished",
                    AutomaticKind::RuntimeUpdateFailed => "sandbox_runtime_update_failed",
                    AutomaticKind::CreditUsedUp => "credit_used_up",
                };
                let (object, cause) = match notice.cause {
                    AutomaticCause::Pause { sandbox, operation } => (sandbox, CauseIdentity::Id(operation)),
                    AutomaticCause::Reminder { sandbox, cycle, .. } => (sandbox, CauseIdentity::Sequence(cycle)),
                    AutomaticCause::Approval { agent, request } => (agent, CauseIdentity::Id(request)),
                    AutomaticCause::RuntimeUpdate { sandbox, operation } => (sandbox, CauseIdentity::Id(operation)),
                    AutomaticCause::ExhaustedCredit { issuer, service, episode } => (issuer, CauseIdentity::BillingEpisode { owner: write.recipient, service, id: episode }),
                };
                &&& automatic_recipient_result(owner, trigger, evidence, Some((write.recipient, notice)))
                &&& write.key.kind@ == kind@
                &&& write.key.object == object
                &&& write.key.cause == cause
                &&& write.upsert
                &&& write.insert_only@ == "$setOnInsert"@
            },
        },
    }
}

pub open spec fn automatic_stage_result(
    owner: &str, trigger: AutomaticTrigger<'_>, evidence: Option<AvailableAction<'_>>,
    result: Result<Option<AutomaticUpsert<'_>>, MissingCreditNoticePlan>,
) -> bool {
    match result {
        Err(_) => trigger is CreditUsedUp && automatic_upsert_result(owner, trigger, evidence, None),
        Ok(write) => (trigger is CreditUsedUp ==> write is Some)
            && automatic_upsert_result(owner, trigger, evidence, write),
    }
}

pub open spec fn automatic_copy_result(
    kind: AutomaticKind, deletion: DeletionPolicy, runtime: RetainedRuntime<'_>,
    result: Option<AutomaticCopy<'_>>,
) -> bool {
    match (kind, deletion) {
        (AutomaticKind::SandboxPaused, _) => result == Some(AutomaticCopy::SandboxPaused),
        (AutomaticKind::FirstReminder, DeletionPolicy::Off) => result == Some(AutomaticCopy::FirstReminder),
        (AutomaticKind::FirstReminder, DeletionPolicy::On { .. }) => result == Some(AutomaticCopy::FirstReminderWithDeletion),
        (AutomaticKind::SecondReminder, DeletionPolicy::Off) => result == Some(AutomaticCopy::SecondReminder),
        (AutomaticKind::SecondReminder, DeletionPolicy::On { earliest_at }) => match earliest_at {
            Some(at) => result == Some(AutomaticCopy::SecondReminderWithDeletion { earliest_at: at }),
            None => result is None,
        },
        (AutomaticKind::AgentApprovalNeeded, _) => result == Some(AutomaticCopy::AgentApprovalNeeded),
        (AutomaticKind::RuntimeUpdateFinished, _) => result == Some(AutomaticCopy::RuntimeUpdateFinished),
        (AutomaticKind::RuntimeUpdateFailed, _) => match runtime {
            RetainedRuntime::Running { version } if version@.len() > 0 =>
                result == Some(AutomaticCopy::RuntimeUpdateFailedRunning { version }),
            RetainedRuntime::Paused { version } if version@.len() > 0 =>
                result == Some(AutomaticCopy::RuntimeUpdateFailedPaused { version }),
            _ => result is None,
        },
        (AutomaticKind::CreditUsedUp, _) => result == Some(AutomaticCopy::CreditUsedUp),
    }
}

pub open spec fn automatic_text_result(copy: AutomaticCopy<'_>, name: &str, result: [TextPart<'_>; 5]) -> bool {
    result@ =~= (match copy {
        AutomaticCopy::SandboxPaused => seq![TextPart::Text("Sandbox "), TextPart::Text(name), TextPart::Text(" is paused."), TextPart::Text(""), TextPart::Text("")],
        AutomaticCopy::FirstReminder => seq![TextPart::Text(name), TextPart::Text(" has been paused for 30 days. Resume it if you still need it."), TextPart::Text(""), TextPart::Text(""), TextPart::Text("")],
        AutomaticCopy::FirstReminderWithDeletion => seq![TextPart::Text(name), TextPart::Text(" has been paused for 30 days. Resume it to keep it. Paused Sandboxes can be deleted after 90 days."), TextPart::Text(""), TextPart::Text(""), TextPart::Text("")],
        AutomaticCopy::SecondReminder => seq![TextPart::Text(name), TextPart::Text(" is still paused. Resume it if you still need it."), TextPart::Text(""), TextPart::Text(""), TextPart::Text("")],
        AutomaticCopy::SecondReminderWithDeletion { earliest_at } => seq![TextPart::Text(name), TextPart::Text(" is still paused and can be deleted from "), TextPart::DeletionDate(earliest_at), TextPart::Text(" on. Resume it to keep it."), TextPart::Text("")],
        AutomaticCopy::AgentApprovalNeeded => seq![TextPart::Text("Agent "), TextPart::Text(name), TextPart::Text(" needs your approval to continue. Review the request."), TextPart::Text(""), TextPart::Text("")],
        AutomaticCopy::RuntimeUpdateFinished => seq![TextPart::Text("Sandbox "), TextPart::Text(name), TextPart::Text(" finished updating."), TextPart::Text(""), TextPart::Text("")],
        AutomaticCopy::RuntimeUpdateFailedRunning { version } => seq![TextPart::Text("The runtime update for Sandbox "), TextPart::Text(name), TextPart::Text(" failed. It is now on "), TextPart::Text(version), TextPart::Text(" and is running.")],
        AutomaticCopy::RuntimeUpdateFailedPaused { version } => seq![TextPart::Text("The runtime update for Sandbox "), TextPart::Text(name), TextPart::Text(" failed. It is now on "), TextPart::Text(version), TextPart::Text(" and is paused.")],
        AutomaticCopy::CreditUsedUp => seq![TextPart::Text("Credit is used up. You can still view your history. Add credit to use your Sandboxes and Agents again."), TextPart::Text(""), TextPart::Text(""), TextPart::Text(""), TextPart::Text("")],
    })
}

pub open spec fn publication_is(
    owner: &str, trigger: AutomaticTrigger<'_>, cause: AutomaticCause<'_>, action: AutomaticAction,
    result: Option<ActionablePublication<'_>>,
) -> bool {
    result == Some(ActionablePublication {
        owner, trigger, action: AvailableAction { subject: owner, cause, action }
    })
}

pub open spec fn published_notice_result(
    before: ResourceObservation<'_>, after: ResourceObservation<'_>, cause: PublishedCause<'_>,
    result: Option<ActionablePublication<'_>>,
) -> bool {
    if before.id@ != after.id@ || before.owner@ != after.owner@ {
        result is None
    } else {
        let object = after.id;
        match cause {
            PublishedCause::SandboxPause { operation, retained_origin } => {
                let inactivity = match retained_origin { Some(origin) => origin@ == "inactivity"@, None => false };
                if before.status@ == "pausing"@ && after.status@ == "paused"@ && inactivity {
                    publication_is(after.owner,
                        AutomaticTrigger::SandboxPaused { sandbox: object, operation, origin: PauseOrigin::Inactivity },
                        AutomaticCause::Pause { sandbox: object, operation }, AutomaticAction::Resume, result)
                } else { result is None }
            },
            PublishedCause::RuntimeUpdate { operation, rollback } => {
                if before.status@ != "rotating"@ { result is None }
                else if !rollback && after.status@ == "active"@ {
                    publication_is(after.owner, AutomaticTrigger::RuntimeUpdateFinished { sandbox: object, operation },
                        AutomaticCause::RuntimeUpdate { sandbox: object, operation }, AutomaticAction::OpenUpdatedSandbox, result)
                } else if rollback && (after.status@ == "active"@ || after.status@ == "paused"@) {
                    publication_is(after.owner, AutomaticTrigger::RuntimeUpdateFailed { sandbox: object, operation },
                        AutomaticCause::RuntimeUpdate { sandbox: object, operation }, AutomaticAction::ReviewFailedUpdate, result)
                } else { result is None }
            },
            PublishedCause::PendingApproval { agent, request } => {
                if agent@ == object@ && after.status@ == "waiting_approval"@ {
                    publication_is(after.owner, AutomaticTrigger::AgentApproval { agent: object, request },
                        AutomaticCause::Approval { agent: object, request }, AutomaticAction::ReviewApproval, result)
                } else { result is None }
            },
        }
    }
}

}
