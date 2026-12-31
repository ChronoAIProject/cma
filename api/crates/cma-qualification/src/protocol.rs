//! Admission and replay of commands on the private qualification socket.

use crate::{admission::same_digest, RevokeCase};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("protocol_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FRAME: usize = 2048;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Mode {
    #[default]
    Control,
    ControlWithOwner,
    Renewal,
    ReceiverRevoke,
    Handoff,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Selection {
    Stop,
    Delete,
    Renewal,
    Handoff,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Request {
    pub sequence: u8,
    pub plan_digest: [u8; 32],
    pub action: Action,
    pub owner_digest: Option<[u8; 32]>,
    pub receiver_digest: Option<[u8; 32]>,
    pub revoke_case: Option<RevokeCase>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Action {
    InspectRevoke,
    Arm,
    Wait,
    Observe,
    CancelOwner,
    Release,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == frame_rule(length)))]
pub fn frame_fits(length: usize) -> bool {
    length <= MAX_FRAME
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == request_rule(length)))]
pub fn request_fits(length: usize) -> bool {
    length != 0 && frame_fits(length)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == store_rule(mode)))]
pub fn needs_store(mode: Mode) -> bool {
    matches!(mode, Mode::Renewal)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Binding {
    Allowed,
    MissingCoordinator,
    WrongStore,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_rule(mode, coordinator, store)))]
pub fn binding(mode: Mode, coordinator: bool, store: bool) -> Binding {
    if !matches!(mode, Mode::Control) && !coordinator {
        Binding::MissingCoordinator
    } else if needs_store(mode) != store {
        Binding::WrongStore
    } else {
        Binding::Allowed
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == selector_rule(mode, agent, invalid)))]
pub fn revoke_selectors(mode: Mode, agent: [u8; 32], invalid: Option<[u8; 32]>) -> bool {
    match (mode, invalid) {
        (Mode::ReceiverRevoke, Some(second)) => !same_digest(agent, second),
        (Mode::ReceiverRevoke, None) => false,
        (_, second) => second.is_none(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == selection_rule(mode, observation, owner)))]
pub fn selection(
    mode: Mode,
    observation: Option<Selection>,
    owner: Option<[u8; 32]>,
) -> Result<Option<Selection>, ()> {
    match (mode, observation, owner) {
        (Mode::Control, Some(Selection::Stop | Selection::Delete), None)
        | (Mode::ControlWithOwner, Some(Selection::Stop | Selection::Delete), Some(_))
        | (Mode::Renewal, Some(Selection::Renewal), Some(_))
        | (Mode::Handoff, Some(Selection::Handoff), Some(_)) => Ok(observation),
        (mode, None, None) if !matches!(mode, Mode::Handoff) => Ok(None),
        _ => Err(()),
    }
}

impl RevokeCase {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == index_rule(self)))]
    pub fn index(self) -> usize {
        match self {
            Self::Stale => 0,
            Self::Invalid => 1,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == arguments_rule(mode, request)))]
pub fn valid_arguments(mode: Mode, request: &Request) -> bool {
    match (mode, request.action) {
        (Mode::ReceiverRevoke, Action::Arm) => {
            request.owner_digest.is_some()
                && request.receiver_digest.is_some()
                && request.revoke_case.is_some()
        }
        (Mode::ReceiverRevoke, Action::InspectRevoke) => {
            request.owner_digest.is_some()
                && request.receiver_digest.is_none()
                && request.revoke_case.is_some()
        }
        (_, Action::InspectRevoke) => false,
        (_, Action::Arm) => request.receiver_digest.is_none() && request.revoke_case.is_none(),
        _ => {
            request.owner_digest.is_none()
                && request.receiver_digest.is_none()
                && request.revoke_case.is_none()
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == optional_digest_rule(left, right)))]
pub fn same_optional_digest(left: Option<[u8; 32]>, right: Option<[u8; 32]>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => same_digest(a, b),
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == replay_rule(request, previous)))]
pub fn same_command(request: &Request, previous: &Request) -> bool {
    let same_action = matches!(
        (request.action, previous.action),
        (Action::InspectRevoke, Action::InspectRevoke)
            | (Action::Arm, Action::Arm)
            | (Action::Wait, Action::Wait)
            | (Action::Observe, Action::Observe)
            | (Action::CancelOwner, Action::CancelOwner)
            | (Action::Release, Action::Release)
    );
    let same_case = matches!(
        (request.revoke_case, previous.revoke_case),
        (None, None)
            | (Some(RevokeCase::Stale), Some(RevokeCase::Stale))
            | (Some(RevokeCase::Invalid), Some(RevokeCase::Invalid))
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(same_action <==> request.action == previous.action) by {
            match request.action {
                Action::InspectRevoke => {},
                Action::Arm => {},
                Action::Wait => {},
                Action::Observe => {},
                Action::CancelOwner => {},
                Action::Release => {},
            }
        }
        assert(same_case <==> request.revoke_case == previous.revoke_case) by {
            match (request.revoke_case, previous.revoke_case) {
                (Some(left), Some(right)) => {
                    assert(left == right <==> ((left is Stale && right is Stale)
                        || (left is Invalid && right is Invalid)));
                },
                _ => {},
            }
        }
    }
    request.sequence == previous.sequence
        && same_digest(request.plan_digest, previous.plan_digest)
        && same_action
        && same_optional_digest(request.owner_digest, previous.owner_digest)
        && same_optional_digest(request.receiver_digest, previous.receiver_digest)
        && same_case
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Command {
    New,
    Replay,
    Mismatch,
    Changed,
    Sequence,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == command_rule(mode, plan, request, history_len, previous)))]
pub fn command(
    mode: Mode,
    plan: [u8; 32],
    request: &Request,
    history_len: usize,
    previous: Option<&Request>,
) -> Command {
    if !same_digest(request.plan_digest, plan) || !valid_arguments(mode, request) {
        return Command::Mismatch;
    }
    if let Some(previous) = previous {
        return if same_command(request, previous) {
            Command::Replay
        } else {
            Command::Changed
        };
    }
    if request.sequence as usize != history_len || request.sequence > 7 {
        return Command::Sequence;
    }
    Command::New
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupArgs<'a> {
    Other,
    Usage,
    Paths(&'a str, &'a str),
}

/// A lone qualification flag anywhere in the argument list still selects this parser.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == startup_rule(args)))]
pub fn startup_args<'a>(args: &[&'a str]) -> StartupArgs<'a> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= args.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] args@[j]@ != "--qualification-plan"@
                && args@[j]@ != "--qualification-control-socket"@,
        decreases args.len() - i
    ))]
    while i < args.len() {
        if args[i] == "--qualification-plan" || args[i] == "--qualification-control-socket" {
            if args.len() != 4 {
                return StartupArgs::Usage;
            }
            if args[0] == "--qualification-plan" && args[2] == "--qualification-control-socket" {
                return StartupArgs::Paths(args[1], args[3]);
            }
            if args[0] == "--qualification-control-socket" && args[2] == "--qualification-plan" {
                return StartupArgs::Paths(args[3], args[1]);
            }
            return StartupArgs::Usage;
        }
        i += 1;
    }
    StartupArgs::Other
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == private_rule(expected_uid, uid, mode)))]
pub fn private_file(expected_uid: u32, uid: u32, mode: u32) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(((mode & 0o077u32) == 0) == (mode % 64u32 == 0)) by(bit_vector);
    }
    expected_uid == uid && mode & 0o077 == 0
}
