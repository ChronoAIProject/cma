use crate::background_checkpoint_validation::{
    background_capture_flags_rule, background_capture_owner_rule,
    background_capture_upload_rule, background_capture_work_rule,
};

verus! {

pub open spec fn background_checkpoint_facts_rule(facts: BackgroundCheckpointFacts) -> bool {
    &&& background_capture_owner_rule(facts.home_sandbox, facts.sandbox, facts.epoch,
        facts.high_water, facts.capture, facts.expected_capture)
    &&& background_capture_work_rule(facts.started_at, facts.ready_at, facts.next_fence, facts.lease)
    &&& background_capture_flags_rule(facts.published, facts.cancelled)
    &&& (facts.generation matches Some(generation) && generation > 0)
}

pub open spec fn checked_background_snapshot_rule<E>(
    observed: Option<(Result<(), E>, bool)>, result: Result<bool, E>,
) -> bool {
    match observed {
        None => result matches Ok(required) && !required,
        Some((Err(error), _)) => result == Err(error),
        Some((Ok(_), ready)) => result == Ok(ready),
    }
}

pub open spec fn checked_background_upload_rule<T, E>(
    uploaded: Option<T>, job_ready: Option<bool>, invalid: E, result: Result<Option<T>, E>,
) -> bool {
    let allowed = uploaded is None || background_capture_upload_rule(job_ready);
    &&& (allowed ==> result == Ok(uploaded))
    &&& (!allowed ==> result == Err(invalid))
}

pub open spec fn checked_checkpoint_manifest_rule<E>(
    computed: Result<String, E>, retained: &str, invalid: E, result: Result<(), E>,
) -> bool {
    match computed {
        Err(error) => result == Err(error),
        Ok(digest) => {
            &&& (digest@ == retained@ ==> result == Ok(()))
            &&& (digest@ != retained@ ==> result == Err(invalid))
        },
    }
}

pub open spec fn checked_checkpoint_history_rule<E>(
    latest: Option<u64>, previous: Option<(u64, Result<(), E>)>,
    invalid: E, result: Result<(), E>,
) -> bool {
    match (latest, previous) {
        (_, None) => result == Ok(()),
        (_, Some((_, Err(error)))) => result == Err(error),
        (Some(new), Some((old, Ok(_)))) => {
            &&& (old < new ==> result == Ok(()))
            &&& (old >= new ==> result == Err(invalid))
        },
        (None, Some((_, Ok(_)))) => result == Err(invalid),
    }
}

}
