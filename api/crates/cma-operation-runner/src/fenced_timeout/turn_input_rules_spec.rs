verus! {

pub open spec fn turn_authority_source_rule<S, X>(
    settings: Option<S>, execution: Option<X>, result: TurnAuthoritySource<S, X>,
) -> bool {
    &&& ((result matches TurnAuthoritySource::Settings(proof) && settings == Some(proof)) <==> settings is Some)
    &&& ((result matches TurnAuthoritySource::Execution(proof) && execution == Some(proof)) <==> settings is None && execution is Some)
    &&& (result is Personal <==> settings is None && execution is None)
}

pub open spec fn equal_input_caller(left: TurnInputCaller<'_>, right: TurnInputCaller<'_>) -> bool {
    &&& left.subject@ == right.subject@
    &&& left.grants@.len() == right.grants@.len()
    &&& forall|i: int| 0 <= i < left.grants@.len() ==> #[trigger] left.grants@[i] == right.grants@[i]
}

pub open spec fn turn_input_permission_rule<E>(
    observed: TurnInputAuthority<'_, E>, result: TurnInputPermission<E>,
) -> bool {
    use TurnInputAuthority as Seen;
    use TurnInputPermission as Next;
    match observed {
        Seen::SettingsCaller(expected, actual) =>
            (result is CheckSettings <==> equal_input_caller(expected, actual))
                && (result is Forbidden <==> !equal_input_caller(expected, actual)),
        Seen::ExecutionCaller(expected, actual) =>
            (result is CheckExecution <==> equal_input_caller(expected, actual))
                && (result is Forbidden <==> !equal_input_caller(expected, actual)),
        Seen::SettingsFence(Ok(())) => result == Next::Accept,
        Seen::SettingsFence(Err(error)) => result == Next::SettingsError(error),
        Seen::ExecutionFence(allowed) | Seen::Personal(allowed) =>
            if allowed { result == Next::Accept } else { result == Next::Forbidden },
    }
}

pub open spec fn turn_input_route_rule<I, M, P, D, E>(
    observed: TurnInputObservation<I, M, P, D, E>, result: TurnInputAction<I, M, P, D, E>,
) -> bool {
    use TurnCanonicalInput as Input;
    use TurnInputAction as Next;
    use TurnInputObservation as Seen;

    match observed {
        Seen::Entry { external_event, durable_execution } =>
            if external_event && !durable_execution {
                result == Next::ExternalRequiresExecution
            } else {
                result == Next::Canonicalize
            },
        Seen::Canonical { command: Err(error), .. }
        | Seen::SteerText(Err(error))
        | Seen::MessageText { text: Err(error), .. } => result == Next::Error(error),
        Seen::Canonical { command: Ok(command), held } => match command {
            Input::Message(input, order, metadata, task) =>
                if held || task is None {
                    result == Next::ReadMessageText(input, order, metadata, task)
                } else {
                    result == Next::TaskRequiresClaim
                },
            Input::Steer(input) => result == Next::ReadSteerText(input),
            Input::Interrupt => result == Next::Interrupt,
            Input::Approval(id, decision) => result == Next::Approval(id, decision),
        },
        Seen::SteerText(Ok(text)) => result == Next::Steer(text),
        Seen::MessageText { text: Ok(text), order, metadata, task } => {
            &&& (order is Linear ==> result == Next::Linear(text, order->Linear_0, metadata, task))
            &&& (order is Conditional ==> result == Next::ConditionalRequiresAdmission)
            &&& (order is Append || order is InterruptAfter ==> result == Next::Message(text, metadata, task))
        },
    }
}

pub open spec fn turn_owned_record<A, P, S, E>(
    identity: TurnAgentIdentity<S>, agent: A, parent: Option<P>, result: TurnOwnedAction<A, P, S, E>,
) -> bool {
    if identity.stopping {
        result == TurnOwnedAction::Refused(TurnOwnedRefusal::Stopping(identity.status))
    } else {
        result == TurnOwnedAction::Ready(agent, parent)
    }
}

pub open spec fn turn_owned_agent_rule<A, P, S, E>(
    requested: &str, observed: TurnOwnedObservation<A, P, S, E>,
    result: TurnOwnedAction<A, P, S, E>,
) -> bool {
    use TurnOwnedAction as Next;
    use TurnOwnedObservation as Seen;
    match observed {
        Seen::Scoped(Err(error)) | Seen::Personal(Err(error)) =>
            result == Next::Refused(TurnOwnedRefusal::Read(error)),
        Seen::Scoped(Ok((None, _))) | Seen::Personal(Ok(None)) =>
            result == Next::Refused(TurnOwnedRefusal::NotFound),
        Seen::Scoped(Ok((Some((identity, agent)), parent))) =>
            if identity.id@ == requested@ {
                turn_owned_record(identity, agent, Some(parent), result)
            } else {
                result == Next::Refused(TurnOwnedRefusal::NotFound)
            },
        Seen::Personal(Ok(Some((identity, agent)))) =>
            if identity.id@ == requested@ {
                result == Next::CheckPersonal(identity, agent)
            } else {
                result == Next::Refused(TurnOwnedRefusal::NotFound)
            },
        Seen::PersonalAccess { identity, agent, allowed } =>
            if identity.id@ == requested@ && allowed {
                turn_owned_record(identity, agent, None, result)
            } else {
                result == Next::Refused(TurnOwnedRefusal::NotFound)
            },
    }
}

}
