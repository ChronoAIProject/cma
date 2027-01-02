//! Permission and command routing for a retained Turn input.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_input_rules_spec.rs");

/// Which authority the shared entry point may consult.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TurnAuthoritySource<S, X> {
    Settings(S),
    Execution(X),
    Personal,
}

// Rule — Consult the retained settings authority first, then the execution authority, then personal access.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_authority_source_rule(settings, execution, result),
))]
pub fn turn_authority_source<S, X>(
    settings: Option<S>,
    execution: Option<X>,
) -> TurnAuthoritySource<S, X> {
    match (settings, execution) {
        (Some(settings), _) => TurnAuthoritySource::Settings(settings),
        (None, Some(execution)) => TurnAuthoritySource::Execution(execution),
        (None, None) => TurnAuthoritySource::Personal,
    }
}

/// The authenticated identity and its complete verified grants.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TurnInputCaller<'a> {
    pub subject: &'a str,
    pub grants: &'a [u32],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnInputAuthority<'a, E> {
    SettingsCaller(TurnInputCaller<'a>, TurnInputCaller<'a>),
    ExecutionCaller(TurnInputCaller<'a>, TurnInputCaller<'a>),
    SettingsFence(Result<(), E>),
    ExecutionFence(bool),
    Personal(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TurnInputPermission<E> {
    CheckSettings,
    CheckExecution,
    Forbidden,
    Accept,
    SettingsError(E),
}

// Rule — Check the entire authenticated caller before reading a held fence and preserve the settings error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_input_permission_rule(observed, result)))]
pub fn turn_input_permission<E>(observed: TurnInputAuthority<'_, E>) -> TurnInputPermission<E> {
    use TurnInputAuthority as Seen;
    use TurnInputPermission as Next;

    let (expected, current, accepted) = match observed {
        Seen::SettingsCaller(expected, current) => (expected, current, Next::CheckSettings),
        Seen::ExecutionCaller(expected, current) => (expected, current, Next::CheckExecution),
        Seen::SettingsFence(Ok(())) | Seen::ExecutionFence(true) | Seen::Personal(true) => {
            return Next::Accept;
        }
        Seen::SettingsFence(Err(error)) => return Next::SettingsError(error),
        Seen::ExecutionFence(false) | Seen::Personal(false) => return Next::Forbidden,
    };
    if expected.subject != current.subject || expected.grants.len() != current.grants.len() {
        return Next::Forbidden;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= expected.grants.len(),
            expected.grants.len() == current.grants.len(),
            expected.subject@ == current.subject@,
            forall|i: int| 0 <= i < index ==> #[trigger] expected.grants@[i] == current.grants@[i],
            (observed is SettingsCaller && observed->SettingsCaller_0 == expected
                && observed->SettingsCaller_1 == current && accepted is CheckSettings)
            || (observed is ExecutionCaller && observed->ExecutionCaller_0 == expected
                && observed->ExecutionCaller_1 == current && accepted is CheckExecution),
        decreases expected.grants.len() - index,
    ))]
    while index < expected.grants.len() {
        if expected.grants[index] != current.grants[index] {
            return Next::Forbidden;
        }
        index += 1;
    }
    accepted
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnInputOrder {
    Append,
    InterruptAfter(u64),
    Linear(Option<u64>),
    Conditional(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnCanonicalInput<I, M, P, D> {
    Message(I, TurnInputOrder, M, Option<P>),
    Steer(I),
    Interrupt,
    Approval(String, D),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnInputObservation<I, M, P, D, E> {
    Entry {
        external_event: bool,
        durable_execution: bool,
    },
    Canonical {
        command: Result<TurnCanonicalInput<I, M, P, D>, E>,
        held: bool,
    },
    SteerText(Result<String, E>),
    MessageText {
        text: Result<String, E>,
        order: TurnInputOrder,
        metadata: M,
        task: Option<P>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TurnInputAction<I, M, P, D, E> {
    Canonicalize,
    ReadMessageText(I, TurnInputOrder, M, Option<P>),
    ReadSteerText(I),
    Steer(String),
    Interrupt,
    Approval(String, D),
    Message(String, M, Option<P>),
    Linear(String, Option<u64>, M, Option<P>),
    Error(E),
    ExternalRequiresExecution,
    TaskRequiresClaim,
    ConditionalRequiresAdmission,
}

// Rule — Keep authority, event custody, canonicalization, task admission and text refusal ahead of the exact command route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_input_route_rule(observed, result)))]
pub fn turn_input_route<I, M, P, D, E>(
    observed: TurnInputObservation<I, M, P, D, E>,
) -> TurnInputAction<I, M, P, D, E> {
    use TurnCanonicalInput as Input;
    use TurnInputAction as Next;
    use TurnInputObservation as Seen;

    match observed {
        Seen::Canonical {
            command: Err(error),
            ..
        }
        | Seen::SteerText(Err(error))
        | Seen::MessageText {
            text: Err(error), ..
        } => Next::Error(error),
        Seen::Entry {
            external_event: true,
            durable_execution: false,
            ..
        } => Next::ExternalRequiresExecution,
        Seen::Entry { .. } => Next::Canonicalize,
        Seen::Canonical {
            command: Ok(command),
            held,
        } => match command {
            Input::Message(input, order, metadata, task) => {
                if task.is_some() && !held {
                    Next::TaskRequiresClaim
                } else {
                    Next::ReadMessageText(input, order, metadata, task)
                }
            }
            Input::Steer(input) => Next::ReadSteerText(input),
            Input::Interrupt => Next::Interrupt,
            Input::Approval(id, decision) => Next::Approval(id, decision),
        },
        Seen::SteerText(Ok(text)) => Next::Steer(text),
        Seen::MessageText {
            text: Ok(text),
            order,
            metadata,
            task,
        } => match order {
            TurnInputOrder::Append | TurnInputOrder::InterruptAfter(_) => {
                Next::Message(text, metadata, task)
            }
            TurnInputOrder::Linear(sequence) => Next::Linear(text, sequence, metadata, task),
            TurnInputOrder::Conditional(_) => Next::ConditionalRequiresAdmission,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TurnOwnedRefusal<S, E> {
    Read(E),
    NotFound,
    Stopping(S),
}

/// A found Agent's original identity and stop state.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct TurnAgentIdentity<S> {
    pub id: String,
    pub stopping: bool,
    pub status: S,
}

/// A scoped read already carries its parent; a personal read must check access after matching the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TurnOwnedObservation<A, P, S, E> {
    Scoped(Result<(Option<(TurnAgentIdentity<S>, A)>, P), E>),
    Personal(Result<Option<(TurnAgentIdentity<S>, A)>, E>),
    PersonalAccess {
        identity: TurnAgentIdentity<S>,
        agent: A,
        allowed: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TurnOwnedAction<A, P, S, E> {
    CheckPersonal(TurnAgentIdentity<S>, A),
    Ready(A, Option<P>),
    Refused(TurnOwnedRefusal<S, E>),
}

// Rule — Preserve the read error and original Agent and parent. Check exact identity before personal access, then refuse a stopping Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_owned_agent_rule(requested, observed, result),
))]
pub fn turn_owned_agent<A, P, S, E>(
    requested: &str,
    observed: TurnOwnedObservation<A, P, S, E>,
) -> TurnOwnedAction<A, P, S, E> {
    use TurnOwnedAction as Next;
    use TurnOwnedObservation as Seen;
    use TurnOwnedRefusal as Refusal;

    let (identity, agent, parent) = match observed {
        Seen::Scoped(Err(error)) | Seen::Personal(Err(error)) => {
            return Next::Refused(Refusal::Read(error));
        }
        Seen::Scoped(Ok((None, _))) | Seen::Personal(Ok(None)) => {
            return Next::Refused(Refusal::NotFound);
        }
        Seen::Scoped(Ok((Some((identity, agent)), parent))) => {
            if identity.id.as_str() != requested {
                return Next::Refused(Refusal::NotFound);
            }
            (identity, agent, Some(parent))
        }
        Seen::Personal(Ok(Some((identity, agent)))) => {
            return if identity.id.as_str() == requested {
                Next::CheckPersonal(identity, agent)
            } else {
                Next::Refused(Refusal::NotFound)
            };
        }
        Seen::PersonalAccess {
            identity,
            agent,
            allowed,
        } => {
            if identity.id.as_str() != requested || !allowed {
                return Next::Refused(Refusal::NotFound);
            }
            (identity, agent, None)
        }
    };
    if identity.stopping {
        return Next::Refused(Refusal::Stopping(identity.status));
    }
    Next::Ready(agent, parent)
}
