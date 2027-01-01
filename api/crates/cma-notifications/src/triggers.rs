//! Plans for in-app notices written with the event that caused them.

use crate::rules::valid_direct_subject;

mod resource_copy;
mod approval_publication;
pub use approval_publication::{pending_publication_requests, ApprovalChange};
#[cfg(verus_keep_ghost)]
pub use approval_publication::{
    approval_change_supersedes, outstanding_publication_request, pending_publication_prefix,
};
pub use resource_copy::{
    approval_copy_matches, approval_copy_owned, automatic_copy_source, sandbox_copy_snapshot,
    AutomaticCopySource,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("triggers_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PauseOrigin {
    Inactivity,
    Credit,
    Manual,
    Other,
}

/// The actual state after a failed runtime update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetainedRuntime<'a> {
    Running { version: &'a str },
    Paused { version: &'a str },
    Unavailable,
}

/// What the current retention policy permits the reminder to say.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeletionPolicy {
    Off,
    On { earliest_at: Option<i64> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReminderNumber {
    First,
    Second,
}

/// Identifiers belong to the transaction that staged the cause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticTrigger<'a> {
    SandboxPaused {
        sandbox: &'a str,
        operation: &'a str,
        origin: PauseOrigin,
    },
    PauseReminder {
        sandbox: &'a str,
        cycle: u64,
        number: ReminderNumber,
    },
    AgentApproval {
        agent: &'a str,
        request: &'a str,
    },
    RuntimeUpdateFinished {
        sandbox: &'a str,
        operation: &'a str,
    },
    RuntimeUpdateFailed {
        sandbox: &'a str,
        operation: &'a str,
    },
    CreditUsedUp {
        issuer: &'a str,
        service: &'a str,
        episode: &'a str,
    },
}

/// A structured key keeps resource and cause identifiers in separate fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticCause<'a> {
    Pause {
        sandbox: &'a str,
        operation: &'a str,
    },
    Reminder {
        sandbox: &'a str,
        cycle: u64,
        number: ReminderNumber,
    },
    Approval {
        agent: &'a str,
        request: &'a str,
    },
    RuntimeUpdate {
        sandbox: &'a str,
        operation: &'a str,
    },
    ExhaustedCredit {
        issuer: &'a str,
        service: &'a str,
        episode: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticDestination<'a> {
    Sandbox(&'a str),
    Agent(&'a str),
    Usage,
}

/// The inbox gets the name through its authorized destination; the failure
/// fields and deletion date come from the cause's retained records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticCopy<'a> {
    SandboxPaused,
    FirstReminder,
    FirstReminderWithDeletion,
    SecondReminder,
    SecondReminderWithDeletion { earliest_at: i64 },
    AgentApprovalNeeded,
    RuntimeUpdateFinished,
    RuntimeUpdateFailedRunning { version: &'a str },
    RuntimeUpdateFailedPaused { version: &'a str },
    CreditUsedUp,
}

/// Only the kind and identifiers belong in the notification record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticKind {
    SandboxPaused,
    FirstReminder,
    SecondReminder,
    AgentApprovalNeeded,
    RuntimeUpdateFinished,
    RuntimeUpdateFailed,
    CreditUsedUp,
}

/// The action must be available to the owner when the cause is staged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticAction {
    Resume,
    ReviewApproval,
    OpenUpdatedSandbox,
    ReviewFailedUpdate,
    AddCredit,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticNotice<'a> {
    pub cause: AutomaticCause<'a>,
    pub destination: AutomaticDestination<'a>,
    pub kind: AutomaticKind,
    pub action: AutomaticAction,
}

/// Turn only supported causes into actionable notices with an exact destination.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures automatic_notice_result(trigger, result)))]
pub fn plan_automatic_notice(trigger: AutomaticTrigger<'_>) -> Option<AutomaticNotice<'_>> {
    Some(match trigger {
        AutomaticTrigger::SandboxPaused {
            sandbox,
            operation,
            origin,
        } => AutomaticNotice {
            cause: AutomaticCause::Pause { sandbox, operation },
            destination: AutomaticDestination::Sandbox(sandbox),
            kind: AutomaticKind::SandboxPaused,
            action: match origin {
                PauseOrigin::Inactivity => AutomaticAction::Resume,
                PauseOrigin::Credit => AutomaticAction::AddCredit,
                PauseOrigin::Manual | PauseOrigin::Other => return None,
            },
        },
        AutomaticTrigger::PauseReminder {
            sandbox,
            cycle,
            number,
        } => AutomaticNotice {
            cause: AutomaticCause::Reminder {
                sandbox,
                cycle,
                number,
            },
            destination: AutomaticDestination::Sandbox(sandbox),
            kind: match number {
                ReminderNumber::First => AutomaticKind::FirstReminder,
                ReminderNumber::Second => AutomaticKind::SecondReminder,
            },
            action: AutomaticAction::Resume,
        },
        AutomaticTrigger::AgentApproval { agent, request } => AutomaticNotice {
            cause: AutomaticCause::Approval { agent, request },
            destination: AutomaticDestination::Agent(agent),
            kind: AutomaticKind::AgentApprovalNeeded,
            action: AutomaticAction::ReviewApproval,
        },
        AutomaticTrigger::RuntimeUpdateFinished { sandbox, operation } => AutomaticNotice {
            cause: AutomaticCause::RuntimeUpdate { sandbox, operation },
            destination: AutomaticDestination::Sandbox(sandbox),
            kind: AutomaticKind::RuntimeUpdateFinished,
            action: AutomaticAction::OpenUpdatedSandbox,
        },
        AutomaticTrigger::RuntimeUpdateFailed { sandbox, operation } => AutomaticNotice {
            cause: AutomaticCause::RuntimeUpdate { sandbox, operation },
            destination: AutomaticDestination::Sandbox(sandbox),
            kind: AutomaticKind::RuntimeUpdateFailed,
            action: AutomaticAction::ReviewFailedUpdate,
        },
        AutomaticTrigger::CreditUsedUp {
            issuer,
            service,
            episode,
        } => AutomaticNotice {
            cause: AutomaticCause::ExhaustedCredit {
                issuer,
                service,
                episode,
            },
            destination: AutomaticDestination::Usage,
            kind: AutomaticKind::CreditUsedUp,
            action: AutomaticAction::AddCredit,
        },
    })
}

/// An authoritative action check on the current resource or billing episode.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AvailableAction<'a> {
    pub subject: &'a str,
    pub cause: AutomaticCause<'a>,
    pub action: AutomaticAction,
}

/// The configured Usage issuer and billing service each allow 256 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credit_notice_identities_result(issuer, service, result)))]
pub fn credit_notice_identities_valid(issuer: &str, service: &str) -> bool {
    let issuer_len = issuer.as_bytes().len();
    let service_len = service.as_bytes().len();
    issuer_len > 0 && issuer_len <= 256 && service_len > 0 && service_len <= 256
}

/// Plan the notice and require action evidence for its owner and exact cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures automatic_recipient_result(owner, trigger, evidence, result)))]
pub fn prepare_automatic_notice<'a>(
    owner: &'a str,
    trigger: AutomaticTrigger<'a>,
    evidence: Option<AvailableAction<'_>>,
) -> Option<(&'a str, AutomaticNotice<'a>)> {
    let notice = plan_automatic_notice(trigger)?;
    let evidence = evidence?;
    let same_cause = match (notice.cause, evidence.cause) {
        (
            AutomaticCause::Pause { sandbox, operation },
            AutomaticCause::Pause {
                sandbox: actual,
                operation: retained,
            },
        ) => {
            valid_direct_subject(sandbox)
                && valid_direct_subject(operation)
                && sandbox == actual
                && operation == retained
        }
        (
            AutomaticCause::Reminder {
                sandbox,
                cycle,
                number,
            },
            AutomaticCause::Reminder {
                sandbox: actual,
                cycle: retained,
                number: ordinal,
            },
        ) => {
            valid_direct_subject(sandbox)
                && sandbox == actual
                && cycle == retained
                && matches!(
                    (number, ordinal),
                    (ReminderNumber::First, ReminderNumber::First)
                        | (ReminderNumber::Second, ReminderNumber::Second)
                )
        }
        (
            AutomaticCause::Approval { agent, request },
            AutomaticCause::Approval {
                agent: actual,
                request: retained,
            },
        ) => {
            valid_direct_subject(agent)
                && valid_direct_subject(request)
                && agent == actual
                && request == retained
        }
        (
            AutomaticCause::RuntimeUpdate { sandbox, operation },
            AutomaticCause::RuntimeUpdate {
                sandbox: actual,
                operation: retained,
            },
        ) => {
            valid_direct_subject(sandbox)
                && valid_direct_subject(operation)
                && sandbox == actual
                && operation == retained
        }
        (
            AutomaticCause::ExhaustedCredit {
                issuer,
                service,
                episode,
            },
            AutomaticCause::ExhaustedCredit {
                issuer: actual,
                service: actual_service,
                episode: retained,
            },
        ) => {
            credit_notice_identities_valid(issuer, service)
                && valid_direct_subject(episode)
                && issuer == actual
                && service == actual_service
                && episode == retained
        }
        _ => false,
    };
    let same_action = matches!(
        (notice.action, evidence.action),
        (AutomaticAction::Resume, AutomaticAction::Resume)
            | (
                AutomaticAction::ReviewApproval,
                AutomaticAction::ReviewApproval
            )
            | (
                AutomaticAction::OpenUpdatedSandbox,
                AutomaticAction::OpenUpdatedSandbox
            )
            | (
                AutomaticAction::ReviewFailedUpdate,
                AutomaticAction::ReviewFailedUpdate
            )
            | (AutomaticAction::AddCredit, AutomaticAction::AddCredit)
    );
    if valid_direct_subject(owner) && owner == evidence.subject && same_cause && same_action {
        Some((owner, notice))
    } else {
        None
    }
}

/// One durable notice key. The updated subject is deliberately outside this key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CauseIdentity<'a> {
    Sequence(u64),
    Id(&'a str),
    BillingEpisode {
        owner: &'a str,
        service: &'a str,
        id: &'a str,
    },
}

/// The store encodes this key as an ordered BSON document.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticKey<'a> {
    pub kind: &'static str,
    pub object: &'a str,
    pub cause: CauseIdentity<'a>,
}

/// The kind, owner and cause are the entire write payload.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticUpsert<'a> {
    pub key: AutomaticKey<'a>,
    pub recipient: &'a str,
    pub upsert: bool,
    pub insert_only: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures automatic_upsert_result(owner, trigger, evidence, result)))]
pub fn plan_automatic_upsert<'a>(
    owner: &'a str,
    trigger: AutomaticTrigger<'a>,
    evidence: Option<AvailableAction<'_>>,
) -> Option<AutomaticUpsert<'a>> {
    let (recipient, notice) = prepare_automatic_notice(owner, trigger, evidence)?;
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
        AutomaticCause::Reminder { sandbox, cycle, .. } => {
            (sandbox, CauseIdentity::Sequence(cycle))
        }
        AutomaticCause::Approval { agent, request } => (agent, CauseIdentity::Id(request)),
        AutomaticCause::RuntimeUpdate { sandbox, operation } => {
            (sandbox, CauseIdentity::Id(operation))
        }
        AutomaticCause::ExhaustedCredit {
            issuer,
            service,
            episode,
        } => (
            issuer,
            CauseIdentity::BillingEpisode {
                owner: recipient,
                service,
                id: episode,
            },
        ),
    };
    Some(AutomaticUpsert {
        key: AutomaticKey {
            kind,
            object,
            cause,
        },
        recipient,
        upsert: true,
        insert_only: "$setOnInsert",
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MissingCreditNoticePlan;

/// An accepted exhaustion must have an upsert before its latches can commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures automatic_stage_result(owner, trigger, evidence, result)))]
pub fn plan_automatic_stage<'a>(
    owner: &'a str,
    trigger: AutomaticTrigger<'a>,
    evidence: Option<AvailableAction<'_>>,
) -> Result<Option<AutomaticUpsert<'a>>, MissingCreditNoticePlan> {
    let write = plan_automatic_upsert(owner, trigger, evidence);
    if write.is_none() && matches!(trigger, AutomaticTrigger::CreditUsedUp { .. }) {
        Err(MissingCreditNoticePlan)
    } else {
        Ok(write)
    }
}

/// Select copy from the records available to the authorized inbox reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures automatic_copy_result(kind, deletion, runtime, result)))]
pub fn plan_automatic_copy<'a>(
    kind: AutomaticKind,
    deletion: DeletionPolicy,
    runtime: RetainedRuntime<'a>,
) -> Option<AutomaticCopy<'a>> {
    Some(match kind {
        AutomaticKind::SandboxPaused => AutomaticCopy::SandboxPaused,
        AutomaticKind::FirstReminder => match deletion {
            DeletionPolicy::Off => AutomaticCopy::FirstReminder,
            DeletionPolicy::On { .. } => AutomaticCopy::FirstReminderWithDeletion,
        },
        AutomaticKind::SecondReminder => match deletion {
            DeletionPolicy::Off => AutomaticCopy::SecondReminder,
            DeletionPolicy::On { earliest_at } => AutomaticCopy::SecondReminderWithDeletion {
                earliest_at: earliest_at?,
            },
        },
        AutomaticKind::AgentApprovalNeeded => AutomaticCopy::AgentApprovalNeeded,
        AutomaticKind::RuntimeUpdateFinished => AutomaticCopy::RuntimeUpdateFinished,
        AutomaticKind::RuntimeUpdateFailed => match runtime {
            RetainedRuntime::Running { version } if !version.is_empty() => {
                AutomaticCopy::RuntimeUpdateFailedRunning { version }
            }
            RetainedRuntime::Paused { version } if !version.is_empty() => {
                AutomaticCopy::RuntimeUpdateFailedPaused { version }
            }
            _ => return None,
        },
        AutomaticKind::CreditUsedUp => AutomaticCopy::CreditUsedUp,
    })
}

/// A deletion date is rendered by the inbox using its existing date formatter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextPart<'a> {
    Text(&'a str),
    DeletionDate(i64),
}

/// Interpolate the name and retained fields from the authorized inbox read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures automatic_text_result(copy, name, result)))]
pub fn automatic_text_parts<'a>(copy: AutomaticCopy<'a>, name: &'a str) -> [TextPart<'a>; 5] {
    match copy {
        AutomaticCopy::SandboxPaused => [
            TextPart::Text("Sandbox "),
            TextPart::Text(name),
            TextPart::Text(" is paused."),
            TextPart::Text(""),
            TextPart::Text(""),
        ],
        AutomaticCopy::FirstReminder => [
            TextPart::Text(name),
            TextPart::Text(" has been paused for 30 days. Resume it if you still need it."),
            TextPart::Text(""),
            TextPart::Text(""),
            TextPart::Text(""),
        ],
        AutomaticCopy::FirstReminderWithDeletion => [
            TextPart::Text(name),
            TextPart::Text(" has been paused for 30 days. Resume it to keep it. Paused Sandboxes can be deleted after 90 days."),
            TextPart::Text(""),
            TextPart::Text(""),
            TextPart::Text(""),
        ],
        AutomaticCopy::SecondReminder => [
            TextPart::Text(name),
            TextPart::Text(" is still paused. Resume it if you still need it."),
            TextPart::Text(""),
            TextPart::Text(""),
            TextPart::Text(""),
        ],
        AutomaticCopy::SecondReminderWithDeletion { earliest_at } => [
            TextPart::Text(name),
            TextPart::Text(" is still paused and can be deleted from "),
            TextPart::DeletionDate(earliest_at),
            TextPart::Text(" on. Resume it to keep it."),
            TextPart::Text(""),
        ],
        AutomaticCopy::AgentApprovalNeeded => [
            TextPart::Text("Agent "),
            TextPart::Text(name),
            TextPart::Text(" needs your approval to continue. Review the request."),
            TextPart::Text(""),
            TextPart::Text(""),
        ],
        AutomaticCopy::RuntimeUpdateFinished => [
            TextPart::Text("Sandbox "),
            TextPart::Text(name),
            TextPart::Text(" finished updating."),
            TextPart::Text(""),
            TextPart::Text(""),
        ],
        AutomaticCopy::RuntimeUpdateFailedRunning { version } => [
            TextPart::Text("The runtime update for Sandbox "),
            TextPart::Text(name),
            TextPart::Text(" failed. It is now on "),
            TextPart::Text(version),
            TextPart::Text(" and is running."),
        ],
        AutomaticCopy::RuntimeUpdateFailedPaused { version } => [
            TextPart::Text("The runtime update for Sandbox "),
            TextPart::Text(name),
            TextPart::Text(" failed. It is now on "),
            TextPart::Text(version),
            TextPart::Text(" and is paused."),
        ],
        AutomaticCopy::CreditUsedUp => [
            TextPart::Text("Credit is used up. You can still view your history. Add credit to use your Sandboxes and Agents again."),
            TextPart::Text(""),
            TextPart::Text(""),
            TextPart::Text(""),
            TextPart::Text(""),
        ],
    }
}

/// One of the guarded producer's resource records, before or after publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceObservation<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub status: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublishedCause<'a> {
    SandboxPause {
        operation: &'a str,
        retained_origin: Option<&'a str>,
    },
    RuntimeUpdate {
        operation: &'a str,
        rollback: bool,
    },
    PendingApproval {
        agent: &'a str,
        request: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActionablePublication<'a> {
    pub owner: &'a str,
    pub trigger: AutomaticTrigger<'a>,
    pub action: AvailableAction<'a>,
}

/// Bind an actionable post-image to the actual resource and owner of its cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_notice_result(before, after, cause, result)))]
pub fn plan_published_notice<'a>(
    before: ResourceObservation<'a>,
    after: ResourceObservation<'a>,
    cause: PublishedCause<'a>,
) -> Option<ActionablePublication<'a>> {
    if before.id != after.id || before.owner != after.owner {
        return None;
    }
    let object = after.id;
    let (trigger, cause, action) = match cause {
        PublishedCause::SandboxPause {
            operation,
            retained_origin,
        } if before.status == "pausing"
            && after.status == "paused"
            && matches!(retained_origin, Some(origin) if origin == "inactivity") =>
        {
            (
                AutomaticTrigger::SandboxPaused {
                    sandbox: object,
                    operation,
                    origin: PauseOrigin::Inactivity,
                },
                AutomaticCause::Pause {
                    sandbox: object,
                    operation,
                },
                AutomaticAction::Resume,
            )
        }
        PublishedCause::RuntimeUpdate {
            operation,
            rollback: false,
        } if before.status == "rotating" && after.status == "active" => (
            AutomaticTrigger::RuntimeUpdateFinished {
                sandbox: object,
                operation,
            },
            AutomaticCause::RuntimeUpdate {
                sandbox: object,
                operation,
            },
            AutomaticAction::OpenUpdatedSandbox,
        ),
        PublishedCause::RuntimeUpdate {
            operation,
            rollback: true,
        } if before.status == "rotating"
            && (after.status == "active" || after.status == "paused") =>
        {
            (
                AutomaticTrigger::RuntimeUpdateFailed {
                    sandbox: object,
                    operation,
                },
                AutomaticCause::RuntimeUpdate {
                    sandbox: object,
                    operation,
                },
                AutomaticAction::ReviewFailedUpdate,
            )
        }
        PublishedCause::PendingApproval { agent, request }
            if agent == object && after.status == "waiting_approval" =>
        {
            (
                AutomaticTrigger::AgentApproval {
                    agent: object,
                    request,
                },
                AutomaticCause::Approval {
                    agent: object,
                    request,
                },
                AutomaticAction::ReviewApproval,
            )
        }
        _ => return None,
    };
    Some(ActionablePublication {
        owner: after.owner,
        trigger,
        action: AvailableAction {
            subject: after.owner,
            cause,
            action,
        },
    })
}
