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
