verus! {

pub open spec fn pause_inactivity_admission(
    requested_at: Option<u64>, eligible_at: Option<u64>, always_on: Option<bool>, result: bool,
) -> bool {
    result == (requested_at is Some && eligible_at is Some
        && requested_at->Some_0 >= eligible_at->Some_0 && always_on != Some(true))
}


    pub open spec fn pause_source_authority_rule(
        retained: &RetainedPauseSource<'_>,
        target: &PauseReplayTarget<'_>,
        accepted: bool,
    ) -> bool {
        let same_runtime = (retained.runtime_id@, retained.home_identity@)
            == (target.runtime_id@, target.home_identity@)
            && (retained.boot_id matches Some(boot) && boot@ == target.boot_id@);
        let same_generation = retained.binding_generation == Some(retained.generation_high_water)
            && target.generation == retained.generation_high_water;
        let same_image = retained.stored_image matches Some(image) && image@ == retained.runtime_image@;
        accepted == (same_runtime && same_generation && same_image)
    }
}
