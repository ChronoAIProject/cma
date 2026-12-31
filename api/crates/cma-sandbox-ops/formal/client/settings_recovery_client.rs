use cma_sandbox_ops::agent_worker::settings_recovery::{
    same_settings_replay, SettingsDelivery, SettingsReplay,
};
use vstd::prelude::*;

verus! {

pub fn check_same_settings_replay_rule() {
    use SettingsDelivery::*;
    let pending = SettingsReplay {
        delivery: DispatchFenced, sequence: 17, runtime_generation: 5, turn_sequence: 8,
        evidence: [None; 15],
    };
    let equal = same_settings_replay(Some(pending), Some(pending));
    let changed = same_settings_replay(Some(pending), Some(SettingsReplay { sequence: 18, ..pending }));
    let recovered = SettingsReplay { delivery: RecoveryRequired, ..pending };
    let delivery_changed = same_settings_replay(Some(pending), Some(recovered));
    let confirmation_raced = same_settings_replay(Some(pending), None);
    let pending_raced = same_settings_replay(None, Some(pending));
    let no_replay = same_settings_replay(None, None);
    assert(equal);
    assert(!changed); // checks same_settings_replay_rule with settings_recovery_client::check_same_settings_replay_rule in skill_cases::settings_recovery_refuses_a_changed_pending_operation
    assert(!delivery_changed);
    assert(!confirmation_raced);
    assert(!pending_raced);
    assert(no_replay);
}

}
