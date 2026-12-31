//! Admission-time setup message and retained replay selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_setup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupKind {
    PublicRepository,
    Repository,
    EmptyWorkspace,
}

// Rule — Verified public source takes precedence over ordinary repositories; desktop instructions follow the admitted machine flag exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_kind_rule(public_source, repository, machine, result)))]
pub fn setup_kind(public_source: bool, repository: bool, machine: bool) -> (SetupKind, bool) {
    let kind = if public_source {
        SetupKind::PublicRepository
    } else if repository {
        SetupKind::Repository
    } else {
        SetupKind::EmptyWorkspace
    };
    (kind, machine)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMessageSource {
    Initial,
    Captured,
    LegacyBuilder,
    None,
}

// Rule — An explicit initial message always wins; choice/public repository behavior may use only captured setup, while normal repository profiles may recover older uncaptured setup and legacy behavior sends none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_source_rule(initial, captured, captured_only, repository_profile, result)))]
pub fn first_message_source(
    initial: bool,
    captured: bool,
    captured_only: bool,
    repository_profile: bool,
) -> FirstMessageSource {
    if initial {
        FirstMessageSource::Initial
    } else if captured_only {
        if captured {
            FirstMessageSource::Captured
        } else {
            FirstMessageSource::None
        }
    } else if repository_profile {
        if captured {
            FirstMessageSource::Captured
        } else {
            FirstMessageSource::LegacyBuilder
        }
    } else {
        FirstMessageSource::None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SetupBehavior {
    Legacy,
    PromptRepository,
    ManagedRepository,
    RepositoryChoice,
    PublicRepository,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FirstMessage<'a> {
    Recorded(&'a str),
    LegacyBuilder,
    None,
}

// Rule — Preserve the exact recorded first message and allow historical rebuilding only for ordinary repository profiles.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_first_message_source_rule(initial, captured, behavior, result)))]
pub fn admitted_first_message_source<'a>(
    initial: Option<&'a str>,
    captured: Option<&'a str>,
    behavior: SetupBehavior,
) -> FirstMessage<'a> {
    let captured_only = matches!(
        behavior,
        SetupBehavior::RepositoryChoice | SetupBehavior::PublicRepository
    );
    let source = first_message_source(
        initial.is_some(),
        captured.is_some(),
        captured_only,
        !matches!(behavior, SetupBehavior::Legacy),
    );
    match (source, initial, captured) {
        (FirstMessageSource::Initial, Some(message), _)
        | (FirstMessageSource::Captured, _, Some(message)) => FirstMessage::Recorded(message),
        (FirstMessageSource::LegacyBuilder, _, _) => FirstMessage::LegacyBuilder,
        _ => FirstMessage::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MessagePurpose {
    Setup,
    Task,
}

// Rule — The explicitly supplied message is a Task. An implicit message can only be Setup.
#[cfg_attr(verus_keep_ghost, verus_spec(purpose => ensures admitted_first_message_purpose_rule(initial, purpose)))]
pub fn admitted_first_message_purpose(initial: Option<&str>) -> MessagePurpose {
    if initial.is_some() {
        MessagePurpose::Task
    } else {
        MessagePurpose::Setup
    }
}
