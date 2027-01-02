verus! {

pub open spec fn paused_revive_changes<'a, Provision>(
    publication: &ReviveRollbackPublication,
    source: &RuntimeBinding,
    home_generation: Option<u64>,
    followup: (Option<&'a str>, Option<ReviveFollowup<'a>>),
    at: &'a str,
    changes: RevivePausedChanges<'a, Provision>,
) -> bool {
    &&& changes.provision is None
    &&& match publication {
        ReviveRollbackPublication::KeepSource =>
            changes.source is None && changes.home_generation is None,
        ReviveRollbackPublication::AdvanceSource(generation) => {
            &&& (changes.source matches Some(binding)
                && binding.runtime_id == source.runtime_id
                && binding.runtime_version == source.runtime_version
                && binding.bound_at == source.bound_at
                && binding.provision_generation == Some(*generation)
                && binding.boot_id is None)
            &&& changes.home_generation == match home_generation {
                Some(_) => Some(*generation),
                None => None,
            }
        },
    }
    &&& match followup {
        (Some(pin), Some(request))
            if request.target@ == pin@ && request.started_at is None
                && request.completed_at is None && request.failed_at is None =>
        {
            changes.followup matches Some(failure)
                && failure.started_at == request.requested_at
                && failure.failed_at == at
                && failure.class == "runtime_update_failed"
                && failure.detail == "the runtime revive before image update did not complete"
        },
        _ => changes.followup is None,
    }
}

#[verifier::prophetic]
pub open spec fn one_paused_model_answer<I, O, F: FnOnce(I) -> O>(call: F, input: I) -> bool {
    &&& call.requires((input,))
    &&& (exists|answer: O| #[trigger] call.ensures((input,), answer))
    &&& (forall|left: O, right: O|
        #[trigger] call.ensures((input,), left) && #[trigger] call.ensures((input,), right)
            ==> left == right)
}

#[verifier::prophetic]
pub open spec fn paused_revive_questions<'a, P, R, E, Stage, Clear, Pause, Validate>(
    publication: &Option<ReviveRollbackPublication>,
    source: &RuntimeBinding,
    home_generation: Option<u64>,
    followup: (Option<&'a str>, Option<ReviveFollowup<'a>>),
    at: &'a str,
    stage: Stage,
    clear: Clear,
    pause: Pause,
    validate: Validate,
) -> bool
where
    Stage: FnOnce(RevivePausedChanges<'a, R>) -> P,
    Clear: FnOnce((P, Option<String>)) -> Result<P, E>,
    Pause: FnOnce((P, SandboxStatus, &'a str)) -> Result<P, E>,
    Validate: FnOnce(&P) -> Result<(), E>,
{
    publication matches Some(plan) ==> forall|changes: RevivePausedChanges<'a, R>|
        #[trigger] paused_revive_changes(plan, source, home_generation, followup, at, changes) ==> {
            &&& one_paused_model_answer(stage, changes)
            &&& (forall|staged: P| #[trigger] stage.ensures((changes,), staged) ==> {
                &&& one_paused_model_answer(clear, (staged, None))
                &&& (forall|cleared: P| #[trigger] clear.ensures(((staged, None),), Ok(cleared)) ==> {
                    &&& one_paused_model_answer(
                        pause, (cleared, SandboxStatus::Paused, at),
                    )
                    &&& (forall|paused: P|
                        #[trigger] pause.ensures(((cleared, SandboxStatus::Paused, at),), Ok(paused))
                            ==> one_paused_model_answer(validate, &paused))
                })
            })
        }
}

#[verifier::prophetic]
pub open spec fn prepare_revive_paused_plan_rule<'a, P, R, E, Stage, Clear, Pause, Validate>(
    publication: &Option<ReviveRollbackPublication>,
    source: &RuntimeBinding,
    home_generation: Option<u64>,
    followup: (Option<&'a str>, Option<ReviveFollowup<'a>>),
    at: &'a str,
    conflict: E,
    stage: Stage,
    clear: Clear,
    pause: Pause,
    validate: Validate,
    result: &Result<P, E>,
) -> bool
where
    Stage: FnOnce(RevivePausedChanges<'a, R>) -> P,
    Clear: FnOnce((P, Option<String>)) -> Result<P, E>,
    Pause: FnOnce((P, SandboxStatus, &'a str)) -> Result<P, E>,
    Validate: FnOnce(&P) -> Result<(), E>,
{
    match publication {
        None => *result == Err(conflict),
        Some(plan) => exists|changes: RevivePausedChanges<'a, R>, staged: P|
            #[trigger] stage.ensures((changes,), staged)
                && paused_revive_changes(plan, source, home_generation, followup, at, changes)
                && exists|clear_answer: Result<P, E>|
                    #[trigger] clear.ensures(((staged, None),), clear_answer) && match clear_answer {
                        Err(error) => *result == Err(error),
                        Ok(cleared) => exists|pause_answer: Result<P, E>|
                            #[trigger] pause.ensures(((cleared, SandboxStatus::Paused, at),), pause_answer)
                                && match pause_answer {
                                    Err(error) => *result == Err(error),
                                    Ok(paused) => exists|check: Result<(), E>|
                                        #[trigger] validate.ensures((&paused,), check)
                                            && *result == match check {
                                                Err(error) => Err(error),
                                                Ok(()) => Ok(paused),
                                            },
                                },
                    },
    }
}

}
