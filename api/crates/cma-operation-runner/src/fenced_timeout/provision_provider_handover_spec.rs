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

#[verifier::prophetic]
pub open spec fn provider_handover_answers<H, C, S, E, F: FnOnce(CleanupComparison<'_, C>) -> bool>(
    observed: ProviderHandover<'_, H, C, S, E>, compare: F,
) -> bool {
    &&& (observed matches ProviderHandover::Prepared { confirmed, recorded: Ok((engine, Some(Some(recorded)))) }
        ==> cleanup_comparison_answer(compare, CleanupComparison::Prepared {
            engine, confirmed: &confirmed, recorded: &recorded,
        }))
    &&& (observed matches ProviderHandover::Checkpoint { journal: Some(proved), cleanup, .. }
        ==> cleanup_comparison_answer(compare, CleanupComparison::Journal(
            proved, if cleanup matches Some(value) { Some(&value) } else { None },
        )))
}

pub open spec fn provider_handover_completion<C, S, E>(
    kind: MajorOpKind, cleanup: Option<C>,
) -> ProviderHandoverAction<C, S, E> {
    if kind is ClaimPreparedSandbox {
        ProviderHandoverAction::ReadStartup(cleanup)
    } else {
        ProviderHandoverAction::Captured(cleanup, None)
    }
}

#[verifier::prophetic]
pub open spec fn provision_provider_handover_result<H, C, S, E, F: FnOnce(CleanupComparison<'_, C>) -> bool>(
    observed: ProviderHandover<'_, H, C, S, E>, compare: F, action: ProviderHandoverAction<C, S, E>,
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
            action == if journaled { Action::ReadClaim } else { Action::CompareJournal(None) },
        Observation::Claim(Ok(row)) =>
            action == Action::CompareJournal(if row matches Some(cleanup) { cleanup } else { None }),
        Observation::Prepared { confirmed, recorded: Ok((engine, stored)) } =>
            if stored matches Some(Some(recorded)) {
                let pair = CleanupComparison::Prepared { engine, confirmed: &confirmed, recorded: &recorded };
                exists |exact: bool| #[trigger] compare.ensures((pair,), exact)
                    && action == if exact { Action::CompareJournal(Some(confirmed)) } else { Action::Pending }
            } else {
                action is Pending
            },
        Observation::Checkpoint { kind, journal, cleanup } => {
            let next = provider_handover_completion(kind, cleanup);
            if journal matches Some(proved) {
                let pair = CleanupComparison::Journal(
                    proved, if cleanup matches Some(value) { Some(&value) } else { None },
                );
                exists |exact: bool| #[trigger] compare.ensures((pair,), exact)
                    && action == if exact { next } else { Action::Pending }
            } else {
                action == next
            }
        },
        Observation::Startup(cleanup, Ok(startup)) => action == Action::Captured(cleanup, Some(startup)),
        Observation::Journaled(Err(error)) | Observation::Claim(Err(error))
        | Observation::Prepared { recorded: Err(error), .. } | Observation::Startup(_, Err(error)) =>
            action == Action::Refuse(error),
    }
}

}
