use vstd::prelude::*;

use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_ops::worker::{
    receiver_provider_replay::{accepted_image_permit, ProviderReplay},
    receiver_replay_access::{image_replay_permit, pause_replay_permit, revive_replay_permit},
};

verus! {
pub fn check_pause_replay_permit_rule(replay: &ProviderReplay<u64, u64>) {
    let result = pause_replay_permit(replay);
    let paused = ProviderReplay::<u64, u64>::Pause(19);
    let revived = ProviderReplay::<u64, u64>::Revive(19);
    let positive = pause_replay_permit(&paused);
    let foreign = pause_replay_permit(&revived);
    assert(positive == Some(&19u64) && foreign is None); // checks pause_replay_permit_rule with receiver_replay_access::check_pause_replay_permit_rule in receiver_provider_replay::replay_access_keeps_the_exact_permit_and_effect
    assert(match replay {
        ProviderReplay::Pause(permit) => result == Some(permit),
        _ => result is None,
    });
}

pub fn check_revive_replay_permit_rule(replay: &ProviderReplay<u64, u64>) {
    let result = revive_replay_permit(replay);
    let revived = ProviderReplay::<u64, u64>::Revive(23);
    let paused = ProviderReplay::<u64, u64>::Pause(23);
    let positive = revive_replay_permit(&revived);
    let foreign = revive_replay_permit(&paused);
    assert(positive == Some(&23u64) && foreign is None); // checks revive_replay_permit_rule with receiver_replay_access::check_revive_replay_permit_rule in receiver_provider_replay::replay_access_keeps_the_exact_permit_and_effect
    assert(match replay {
        ProviderReplay::Revive(permit) => result == Some(permit),
        _ => result is None,
    });
}

pub fn check_image_replay_permit_rule(replay: &ProviderReplay<u64, u64>, effect: ImageUpdateEffect) {
    let result = image_replay_permit(replay, effect);
    let anchor = ProviderReplay::<u64, u64>::ImageUpdate(ImageUpdateEffect::StartAnchor, 29);
    let same = image_replay_permit(&anchor, ImageUpdateEffect::StartAnchor);
    let different = image_replay_permit(&anchor, ImageUpdateEffect::StartTarget);
    assert(same == Some(&29u64) && different is None); // checks image_replay_permit_rule with receiver_replay_access::check_image_replay_permit_rule in receiver_provider_replay::replay_access_keeps_the_exact_permit_and_effect
    assert(match replay {
        ProviderReplay::ImageUpdate(observed, permit) if *observed == effect => result == Some(permit),
        _ => result is None,
    });
}

pub fn check_accepted_image_permit_rule(effect: ImageUpdateEffect, observed: Confirmed<Option<u64>>) {
    let result = accepted_image_permit(effect, observed);
    let accepted = accepted_image_permit(ImageUpdateEffect::StartAnchor, Confirmed::Replayed(Some(37u64)));
    let stale = accepted_image_permit::<u64>(ImageUpdateEffect::StartAnchor, Confirmed::StaleFence);
    let empty = accepted_image_permit::<u64>(ImageUpdateEffect::StartTarget, Confirmed::Applied(None));
    assert(accepted == Some((ImageUpdateEffect::StartAnchor, 37u64)) && stale is None && empty is None); // checks accepted_image_permit_rule with receiver_replay_access::check_accepted_image_permit_rule in receiver_provider_replay::image_replay_keeps_the_selected_effect_and_exact_committed_permit
    assert(match observed {
        Confirmed::Applied(Some(value)) | Confirmed::Replayed(Some(value)) => result == Some((effect, value)),
        _ => result is None,
    });
}
}
