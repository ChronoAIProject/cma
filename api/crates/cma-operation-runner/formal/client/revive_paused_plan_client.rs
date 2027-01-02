use cma_operation_runner::fenced_timeout::revive_paused_plan::*;
use cma_operation_runner::fenced_timeout::revive_rules::ReviveRollbackPublication;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

fn retained_source() -> (source: RuntimeBinding)
    ensures source.boot_id is Some && source.provision_generation == Some(2u64),
{
    RuntimeBinding {
        boot_id: Some("boot".to_string()),
        runtime_id: "retained".to_string(),
        runtime_version: "image-1".to_string(),
        provision_generation: Some(2),
        bound_at: "asked".to_string(),
    }
}

fn advanced_source(source: RuntimeBinding, generation: u64) -> (pair: (RuntimeBinding, RuntimeBinding))
    ensures
        pair.0.runtime_id == source.runtime_id
        && pair.0.runtime_version == source.runtime_version
        && pair.0.bound_at == source.bound_at
        && pair.0.provision_generation == source.provision_generation
        && pair.0.boot_id == source.boot_id
        && pair.1.runtime_id == source.runtime_id
        && pair.1.runtime_version == source.runtime_version
        && pair.1.bound_at == source.bound_at
        && pair.1.provision_generation == Some(generation)
        && pair.1.boot_id is None,
{
    let changed = RuntimeBinding {
        boot_id: None,
        runtime_id: source.runtime_id.clone(),
        runtime_version: source.runtime_version.clone(),
        provision_generation: Some(generation),
        bound_at: source.bound_at.clone(),
    };
    assert(changed.runtime_id@ == source.runtime_id@);
    assert(changed.runtime_version@ == source.runtime_version@);
    assert(changed.bound_at@ == source.bound_at@);
    assert(changed.runtime_id == source.runtime_id);
    assert(changed.runtime_version == source.runtime_version);
    assert(changed.bound_at == source.bound_at);
    (source, changed)
}

fn stage_parent(_changes: RevivePausedChanges<'_, u8>) -> (parent: u8)
    ensures parent == 1u8,
{
    1u8
}

fn clear_parent(input: (u8, Option<String>)) -> (result: Result<u8, u8>)
    ensures result == if input.0 == 1 && input.1 is None { Ok(2u8) } else { Err(90u8) },
{
    if input.0 == 1 && input.1.is_none() { Ok(2) } else { Err(90) }
}

fn pause_parent(input: (u8, SandboxStatus, &str)) -> (result: Result<u8, u8>)
    ensures result == if input.0 == 2 && input.1 == SandboxStatus::Paused { Ok(7u8) } else { Err(91u8) },
{
    if input.0 == 2 && input.1 == SandboxStatus::Paused { Ok(7) } else { Err(91) }
}

fn validate_parent(parent: &u8) -> (result: Result<(), u8>)
    ensures result == if *parent == 7 { Ok(()) } else { Err(92u8) },
{
    if *parent == 7 { Ok(()) } else { Err(92) }
}

fn clear_first_error(_input: (u8, Option<String>)) -> (result: Result<u8, u8>)
    ensures result == Err(3u8),
{
    Err(3)
}

fn pause_first_error(_input: (u8, SandboxStatus, &str)) -> (result: Result<u8, u8>)
    ensures result == Err(4u8),
{
    Err(4)
}

fn validate_first_error(_parent: &u8) -> (result: Result<(), u8>)
    ensures result == Err(5u8),
{
    Err(5)
}

fn stage_unready(_changes: RevivePausedChanges<'_, u8>) -> (parent: u8)
    requires false,
    ensures parent == 1u8,
{
    1u8
}

fn clear_unready(_input: (u8, Option<String>)) -> (result: Result<u8, u8>)
    requires false,
    ensures result is Err,
{
    Err(0)
}

fn pause_unready(_input: (u8, SandboxStatus, &str)) -> (result: Result<u8, u8>)
    requires false,
    ensures result is Err,
{
    Err(0)
}

fn validate_unready(_parent: &u8) -> (result: Result<(), u8>)
    requires false,
    ensures result is Err,
{
    Err(0)
}

proof fn paused_steps_have_one_answer<
    'a,
    Clear: FnOnce((u8, Option<String>)) -> Result<u8, u8>,
    Pause: FnOnce((u8, SandboxStatus, &'a str)) -> Result<u8, u8>,
    Validate: FnOnce(&u8) -> Result<(), u8>,
>(
    publication: Option<ReviveRollbackPublication>,
    source: &RuntimeBinding,
    home: Option<u64>,
    followup: (Option<&'a str>, Option<ReviveFollowup<'a>>),
    at: &'a str,
    clear: Clear,
    pause: Pause,
    validate: Validate,
)
    requires
        forall |changes: RevivePausedChanges<'a, u8>|
            #[trigger] one_paused_model_answer(stage_parent, changes),
        forall |input: (u8, Option<String>)| #[trigger] one_paused_model_answer(clear, input),
        forall |input: (u8, SandboxStatus, &'a str)| #[trigger] one_paused_model_answer(pause, input),
        forall |parent: &u8| #[trigger] one_paused_model_answer(validate, parent),
    ensures paused_revive_questions(
        &publication, source, home, followup, at, stage_parent, clear, pause, validate,
    ),
{
    match &publication {
        None => {},
        Some(plan) => {
            assert forall |changes: RevivePausedChanges<'a, u8>|
                #[trigger] paused_revive_changes(plan, source, home, followup, at, changes)
                implies one_paused_model_answer(stage_parent, changes)
                    && forall |staged: u8|
                        #[trigger] stage_parent.ensures((changes,), staged)
                        implies one_paused_model_answer(clear, (staged, None))
                            && forall |cleared: u8|
                                #[trigger] clear.ensures(((staged, None),), Ok(cleared))
                                implies one_paused_model_answer(pause, (cleared, SandboxStatus::Paused, at))
                                    && forall |paused: u8|
                                        #[trigger] pause.ensures(
                                            ((cleared, SandboxStatus::Paused, at),),
                                            Ok(paused),
                                        ) implies one_paused_model_answer(validate, &paused)
            by {
                assert(one_paused_model_answer(stage_parent, changes));
                assert forall |staged: u8| #[trigger] stage_parent.ensures((changes,), staged)
                    implies one_paused_model_answer(clear, (staged, None))
                        && forall |cleared: u8|
                            #[trigger] clear.ensures(((staged, None),), Ok(cleared))
                            implies one_paused_model_answer(pause, (cleared, SandboxStatus::Paused, at))
                                && forall |paused: u8|
                                    #[trigger] pause.ensures(
                                        ((cleared, SandboxStatus::Paused, at),),
                                        Ok(paused),
                                    ) implies one_paused_model_answer(validate, &paused)
                by {
                    assert(one_paused_model_answer(clear, (staged, None)));
                    assert forall |cleared: u8|
                        #[trigger] clear.ensures(((staged, None),), Ok(cleared))
                        implies one_paused_model_answer(pause, (cleared, SandboxStatus::Paused, at))
                            && forall |paused: u8|
                                #[trigger] pause.ensures(
                                    ((cleared, SandboxStatus::Paused, at),),
                                    Ok(paused),
                                ) implies one_paused_model_answer(validate, &paused)
                    by {
                        assert(one_paused_model_answer(pause, (cleared, SandboxStatus::Paused, at)));
                        assert forall |paused: u8|
                            #[trigger] pause.ensures(((cleared, SandboxStatus::Paused, at),), Ok(paused))
                            implies one_paused_model_answer(validate, &paused)
                        by {
                            assert(one_paused_model_answer(validate, &paused));
                        }
                    }
                }
            }
        },
    }
    assert(paused_revive_questions(
        &publication, source, home, followup, at, stage_parent, clear, pause, validate,
    ));
}

pub fn paused_revive_stages_exact_changes_and_returns_the_first_refusal() {
    let at: &str = "at";
    let present_home = Some(2u64);
    let absent_home: Option<u64> = None;
    let conflict = 9u8;
    let open_request = ReviveFollowup {
        target: "image-2",
        requested_at: "asked",
        started_at: None,
        completed_at: None,
        failed_at: None,
    };
    let started_request = ReviveFollowup {
        target: "image-2",
        requested_at: "asked",
        started_at: Some("began"),
        completed_at: None,
        failed_at: None,
    };
    let completed_request = ReviveFollowup {
        target: "image-2",
        requested_at: "asked",
        started_at: None,
        completed_at: Some("done"),
        failed_at: None,
    };
    let wrong_followup = (Some("other"), Some(open_request));
    let matched_followup = (Some("image-2"), Some(open_request));
    let started_followup = (Some("image-2"), Some(started_request));
    let completed_followup = (Some("image-2"), Some(completed_request));
    let unpinned_followup = (None, Some(open_request));
    let failure = ReviveFollowupFailure {
        started_at: open_request.requested_at,
        failed_at: at,
        class: "runtime_update_failed",
        detail: "the runtime revive before image update did not complete",
    };
    let keep_changes = RevivePausedChanges {
        source: None,
        home_generation: None,
        provision: None::<u8>,
        followup: None,
    };
    let (present_source, present_binding) = advanced_source(retained_source(), 3);
    let (started_source, started_binding) = advanced_source(retained_source(), 3);
    let matched_changes = RevivePausedChanges {
        source: Some(present_binding),
        home_generation: Some(3u64),
        provision: None::<u8>,
        followup: Some(failure),
    };
    assert(matched_changes.source matches Some(binding) && binding.boot_id is None && binding.provision_generation == Some(3u64) && binding.runtime_id == present_source.runtime_id && binding.runtime_version == present_source.runtime_version && binding.bound_at == present_source.bound_at);
    let started_changes = RevivePausedChanges {
        source: Some(started_binding),
        home_generation: None,
        provision: None::<u8>,
        followup: None,
    };
    assert(started_changes.source matches Some(binding) && binding.boot_id is None && binding.provision_generation == Some(3u64) && binding.runtime_id == started_source.runtime_id && binding.runtime_version == started_source.runtime_version && binding.bound_at == started_source.bound_at);
    let keep_source = retained_source();
    let pause_source = retained_source();
    let validate_source = retained_source();
    let absent_source = retained_source();
    proof {
        reveal_strlit("image-2");
        reveal_strlit("other");
        assert("image-2"@ != "other"@);
        assert(open_request.target@ == "image-2"@);
        assert(wrong_followup.0 matches Some(pin) && pin@ != open_request.target@);
        assert(matched_followup.0 matches Some(pin) && pin@ == open_request.target@);
        assert(open_request.started_at is None && open_request.completed_at is None && open_request.failed_at is None);
        assert(started_request.started_at is Some);
        assert(completed_request.completed_at is Some);
        assert(present_source.boot_id is Some && present_source.provision_generation == Some(2u64));
        assert(started_source.boot_id is Some && started_source.provision_generation == Some(2u64));
        assert(matched_changes.source matches Some(binding) && binding.boot_id is None && binding.provision_generation == Some(3u64) && binding.runtime_id == present_source.runtime_id && binding.runtime_version == present_source.runtime_version && binding.bound_at == present_source.bound_at);
        assert(started_changes.source matches Some(binding) && binding.boot_id is None && binding.provision_generation == Some(3u64) && binding.runtime_id == started_source.runtime_id && binding.runtime_version == started_source.runtime_version && binding.bound_at == started_source.bound_at);
        assert(keep_changes.source is None && keep_changes.home_generation is None);
        assert(keep_changes.provision is None && keep_changes.followup is None);
        assert(matched_changes.provision is None && matched_changes.home_generation == Some(3u64));
        assert(matched_changes.home_generation != present_home);
        assert(matched_changes.followup matches Some(observed) && observed.started_at == open_request.requested_at && observed.failed_at == at && observed.class == "runtime_update_failed" && observed.detail == "the runtime revive before image update did not complete");
        assert(started_changes.provision is None && started_changes.home_generation is None && started_changes.followup is None);
        assert(paused_revive_changes(&ReviveRollbackPublication::KeepSource, &keep_source, present_home, wrong_followup, at, keep_changes));
        assert(paused_revive_changes(&ReviveRollbackPublication::KeepSource, &pause_source, present_home, completed_followup, at, keep_changes));
        assert(paused_revive_changes(&ReviveRollbackPublication::KeepSource, &validate_source, present_home, unpinned_followup, at, keep_changes));
        assert(paused_revive_changes(&ReviveRollbackPublication::AdvanceSource(3), &present_source, present_home, matched_followup, at, matched_changes));
        assert(paused_revive_changes(&ReviveRollbackPublication::AdvanceSource(3), &started_source, absent_home, started_followup, at, started_changes));
        assert forall |changes: RevivePausedChanges<'static, u8>| #[trigger] one_paused_model_answer(stage_parent, changes) by {
            assert(stage_parent.ensures((changes,), 1u8));
        }
        assert forall |input: (u8, Option<String>)| #[trigger] one_paused_model_answer(clear_parent, input) by {
            let answer = if input.0 == 1 && input.1 is None { Ok(2u8) } else { Err(90u8) };
            assert(clear_parent.ensures((input,), answer));
        }
        assert forall |input: (u8, SandboxStatus, &str)| #[trigger] one_paused_model_answer(pause_parent, input) by {
            let answer = if input.0 == 2 && input.1 == SandboxStatus::Paused { Ok(7u8) } else { Err(91u8) };
            assert(pause_parent.ensures((input,), answer));
        }
        assert forall |parent: &u8| #[trigger] one_paused_model_answer(validate_parent, parent) by {
            let answer = if *parent == 7 { Ok(()) } else { Err(92u8) };
            assert(validate_parent.ensures((parent,), answer));
        }
        assert forall |input: (u8, Option<String>)| #[trigger] one_paused_model_answer(clear_first_error, input) by {
            assert(clear_first_error.ensures((input,), Err(3u8)));
        }
        assert forall |input: (u8, SandboxStatus, &str)| #[trigger] one_paused_model_answer(pause_first_error, input) by {
            assert(pause_first_error.ensures((input,), Err(4u8)));
        }
        assert forall |parent: &u8| #[trigger] one_paused_model_answer(validate_first_error, parent) by {
            assert(validate_first_error.ensures((parent,), Err(5u8)));
        }
        assert(stage_parent.ensures((keep_changes,), 1u8));
        assert(stage_parent.ensures((matched_changes,), 1u8));
        assert(stage_parent.ensures((started_changes,), 1u8));
        assert(clear_parent.ensures(((1u8, None),), Ok(2u8)));
        assert(pause_parent.ensures(((2u8, SandboxStatus::Paused, at),), Ok(7u8)));
        assert(validate_parent.ensures((&7u8,), Ok(())));
        assert(clear_first_error.ensures(((1u8, None),), Err(3u8)));
        assert(pause_first_error.ensures(((2u8, SandboxStatus::Paused, at),), Err(4u8)));
        assert(validate_first_error.ensures((&7u8,), Err(5u8)));
        assert(one_paused_model_answer(stage_parent, keep_changes));
        assert(one_paused_model_answer(stage_parent, matched_changes));
        assert(one_paused_model_answer(stage_parent, started_changes));
        assert(one_paused_model_answer(clear_parent, (1u8, None)));
        assert(one_paused_model_answer(pause_parent, (2u8, SandboxStatus::Paused, at)));
        assert(one_paused_model_answer(validate_parent, &7u8));
        assert(one_paused_model_answer(clear_first_error, (1u8, None)));
        assert(one_paused_model_answer(pause_first_error, (2u8, SandboxStatus::Paused, at)));
        assert(one_paused_model_answer(validate_first_error, &7u8));
        assert forall |changes: RevivePausedChanges<'static, u8>| !stage_unready.requires((changes,)) by {}
        assert(!clear_unready.requires(((1u8, None),)));
        assert(!pause_unready.requires(((2u8, SandboxStatus::Paused, at),)));
        assert(!validate_unready.requires((&7u8,)));
        assert(paused_revive_questions(&None, &absent_source, present_home, matched_followup, at, stage_unready, clear_unready, pause_unready, validate_unready));
        paused_steps_have_one_answer(Some(ReviveRollbackPublication::KeepSource), &keep_source, present_home, wrong_followup, at, clear_parent, pause_parent, validate_parent);
        paused_steps_have_one_answer(Some(ReviveRollbackPublication::AdvanceSource(3)), &present_source, present_home, matched_followup, at, clear_parent, pause_parent, validate_parent);
        paused_steps_have_one_answer(Some(ReviveRollbackPublication::AdvanceSource(3)), &started_source, absent_home, started_followup, at, clear_first_error, pause_parent, validate_parent);
        paused_steps_have_one_answer(Some(ReviveRollbackPublication::KeepSource), &pause_source, present_home, completed_followup, at, clear_parent, pause_first_error, validate_parent);
        paused_steps_have_one_answer(Some(ReviveRollbackPublication::KeepSource), &validate_source, present_home, unpinned_followup, at, clear_parent, pause_parent, validate_first_error);
    }
    let absent = prepare_revive_paused_plan(
        None, absent_source, present_home, matched_followup, at, conflict,
        stage_unready, clear_unready, pause_unready, validate_unready,
    );
    let kept = prepare_revive_paused_plan(
        Some(ReviveRollbackPublication::KeepSource), keep_source, present_home, wrong_followup, at, conflict,
        stage_parent, clear_parent, pause_parent, validate_parent,
    );
    let present = prepare_revive_paused_plan(
        Some(ReviveRollbackPublication::AdvanceSource(3)), present_source, present_home, matched_followup, at, conflict,
        stage_parent, clear_parent, pause_parent, validate_parent,
    );
    let clear_stopped = prepare_revive_paused_plan(
        Some(ReviveRollbackPublication::AdvanceSource(3)), started_source, absent_home, started_followup, at, conflict,
        stage_parent, clear_first_error, pause_parent, validate_parent,
    );
    let pause_stopped = prepare_revive_paused_plan(
        Some(ReviveRollbackPublication::KeepSource), pause_source, present_home, completed_followup, at, conflict,
        stage_parent, clear_parent, pause_first_error, validate_parent,
    );
    let validate_stopped = prepare_revive_paused_plan(
        Some(ReviveRollbackPublication::KeepSource), validate_source, present_home, unpinned_followup, at, conflict,
        stage_parent, clear_parent, pause_parent, validate_first_error,
    );
    assert(absent == Err(conflict) && kept == Ok(7u8) && kept != Ok(1u8) && kept != Ok(2u8) && present == Ok(7u8) && clear_stopped == Err(3u8) && pause_stopped == Err(4u8) && validate_stopped == Err(5u8) && present_home == Some(2u64) && absent_home is None && keep_changes.provision is None && keep_changes.source is None && keep_changes.home_generation is None && keep_changes.followup is None && matched_changes.provision is None && matched_changes.home_generation == Some(3u64) && matched_changes.source matches Some(binding) && binding.boot_id is None && binding.provision_generation == Some(3u64) && matched_changes.followup matches Some(observed) && observed.started_at == "asked" && observed.failed_at == at && observed.class == "runtime_update_failed" && observed.detail == "the runtime revive before image update did not complete" && started_changes.provision is None && started_changes.home_generation is None && started_changes.followup is None); // checks prepare_revive_paused_plan_rule with revive_paused_plan_client::paused_revive_stages_exact_changes_and_returns_the_first_refusal in fenced_timeout::revive_paused_plan::paused_revive_stages_exact_changes_and_returns_the_first_refusal
}

}
