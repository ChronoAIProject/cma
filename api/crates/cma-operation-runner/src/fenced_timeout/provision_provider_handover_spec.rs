verus! {

#[verifier::prophetic]
pub open spec fn cleanup_comparison_answer<C, F: FnOnce(CleanupComparison<'_, C>) -> bool>(
    compare: F, input: CleanupComparison<'_, C>,
) -> bool {
    &&& compare.requires((input,))
    &&& exists |answer: bool| #[trigger] compare.ensures((input,), answer)
    &&& forall |first: bool, second: bool|
        #[trigger] compare.ensures((input,), first) && #[trigger] compare.ensures((input,), second)
        ==> first == second
}

pub open spec fn prepared_cleanup_question<'a, C>(
    engine: bool, confirmed: &'a C, recorded: &'a C,
) -> CleanupComparison<'a, C> {
    if engine {
        CleanupComparison::PreparedEngine(confirmed, recorded)
    } else {
        CleanupComparison::PreparedLegacy(confirmed, recorded)
    }
}

#[verifier::prophetic]
pub open spec fn provider_handover_answers<H, J, C, S, E, F: FnOnce(CleanupComparison<'_, C>) -> bool>(
    observed: ProviderHandover<'_, H, J, C, S, E>, compare: F,
) -> bool {
    &&& (observed matches ProviderHandover::Prepared { confirmed, recorded: Ok((engine, Some(Some(recorded)))) }
        ==> cleanup_comparison_answer(compare, prepared_cleanup_question(engine, &confirmed, &recorded)))
    &&& (observed matches ProviderHandover::Checkpoint { journal: Some(proved), cleanup, .. }
        ==> cleanup_comparison_answer(compare, CleanupComparison::Journal(
            proved, match cleanup { Some(value) => Some(&value), None => None },
        )))
}

pub open spec fn provider_handover_completion<J, C, S, E>(
    kind: MajorOpKind, cleanup: Option<C>,
) -> ProviderHandoverAction<J, C, S, E> {
    if kind is ClaimPreparedSandbox {
        ProviderHandoverAction::ReadStartup(cleanup)
    } else {
        ProviderHandoverAction::Captured(cleanup, None)
    }
}

#[verifier::prophetic]
pub open spec fn provision_provider_handover_result<H, J, C, S, E, F: FnOnce(CleanupComparison<'_, C>) -> bool>(
    observed: ProviderHandover<'_, H, J, C, S, E>, compare: F, action: ProviderHandoverAction<J, C, S, E>,
) -> bool {
    use ProviderHandover as Observation;
    use ProviderHandoverAction as Action;

    match observed {
        Observation::Begin { kind, detached, prepared } => {
            &&& (detached is Some ==> action == Action::CompareJournal(detached))
            &&& (detached is None && kind is ProvisionSandbox ==> action is CheckNativeHome)
            &&& (detached is None && kind is ClaimPreparedSandbox ==> (
                (prepared is None && action is Conflict)
                    || (prepared matches Some(expected) && action == Action::ReadPrepared(expected))
            ))
            &&& (detached is None && !(kind is ClaimPreparedSandbox) && !(kind is ProvisionSandbox)
                ==> action == Action::CompareJournal(None))
        },
        Observation::NativeHome(present) =>
            action == if present is Some { Action::ReadJournal } else { Action::CompareJournal(None) },
        Observation::Journaled(Ok(journaled)) =>
            action == if journaled { Action::OpenClaim } else { Action::CompareJournal(None) },
        Observation::JournalOpened(Ok(journal)) => action == Action::ReadClaim(journal),
        Observation::Claim(Ok(row)) =>
            action == Action::CompareJournal(match row { Some(cleanup) => cleanup, None => None }),
        Observation::Prepared { confirmed, recorded: Ok((engine, stored)) } =>
            match stored {
                Some(Some(recorded)) => {
                    let pair = prepared_cleanup_question(engine, &confirmed, &recorded);
                    exists |exact: bool| #[trigger] compare.ensures((pair,), exact)
                        && action == if exact { Action::CompareJournal(Some(confirmed)) } else { Action::Pending }
                },
                _ => action is Pending,
            },
        Observation::Checkpoint { kind, journal, cleanup } => {
            let next = provider_handover_completion(kind, cleanup);
            match journal {
                Some(proved) => {
                    let pair = CleanupComparison::Journal(
                        proved, match cleanup { Some(value) => Some(&value), None => None },
                    );
                    exists |exact: bool| #[trigger] compare.ensures((pair,), exact)
                        && action == if exact { next } else { Action::Pending }
                },
                None => action == next,
            }
        },
        Observation::Startup(cleanup, Ok(startup)) => action == Action::Captured(cleanup, Some(startup)),
        Observation::Journaled(Err(error)) | Observation::JournalOpened(Err(error)) | Observation::Claim(Err(error))
        | Observation::Prepared { recorded: Err(error), .. } | Observation::Startup(_, Err(error)) =>
            action == Action::Refuse(error),
    }
}

}
