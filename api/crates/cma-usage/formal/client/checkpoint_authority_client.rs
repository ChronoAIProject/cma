use cma_usage::checkpoint_authority_rules::*;
use vstd::prelude::*;

verus! {

fn only_the_same_live_source_uses_its_actual_generation() {
    let live = UsageCheckpointAuthority {
        sandbox_id: "sandbox".to_string(), owner: "owner".to_string(), created_at: "created".to_string(),
        retired: false, generation: Some(7), operation: Some(("operation".to_string(), 14)),
    };
    let other_fence = UsageCheckpointAuthority {
        sandbox_id: "sandbox".to_string(), owner: "owner".to_string(), created_at: "created".to_string(),
        retired: false, generation: Some(7), operation: Some(("operation".to_string(), 15)),
    };
    let retired = UsageCheckpointAuthority {
        sandbox_id: "sandbox".to_string(), owner: "owner".to_string(), created_at: "created".to_string(),
        retired: true, generation: Some(7), operation: Some(("operation".to_string(), 14)),
    };
    let normal = checkpoint_authority(Some(&live), Some(&live));
    let changed = checkpoint_authority(Some(&live), Some(&other_fence));
    let stored_retirement = checkpoint_authority(Some(&retired), Some(&retired));
    let missing = checkpoint_authority(Some(&live), None);
    let absent = checkpoint_authority(None, None);
    assert(normal matches CheckpointAuthorityPlan::FenceGeneration(generation) && generation == 7); // checks checkpoint_authority_rule as checkpoint_authority with only_the_same_live_source_uses_its_actual_generation in checkpoint_sweep::same_live_source_uses_its_actual_generation
    assert(changed is Superseded);
    assert(stored_retirement is ObserveUnfenced);
    assert(missing is Superseded);
    assert(absent is Unchanged);
}

}
