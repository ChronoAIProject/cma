use cma_core_store::workspace_effect_target::{
    effect_pin_filter,
    rules::{
        effect_generation, effect_kind, effect_parent_matches, effect_runtime, EffectOperation,
        EffectRuntime,
    },
};
use cma_sandbox_domain::lease::OpExecPhase;
use mongodb::bson::doc;

#[test]
fn effect_target_keeps_the_exact_parent_runtime_and_window() {
    assert!(effect_parent_matches(
        "sandbox", "sandbox", "owner", "owner"
    ));
    assert!(!effect_parent_matches("sandbox", "other", "owner", "owner"));
    assert!(!effect_parent_matches(
        "sandbox", "sandbox", "owner", "other"
    ));
    assert_eq!(
        effect_kind("preparing", EffectOperation::Create),
        Some(("preparing", "create_workspace"))
    );
    assert_eq!(
        effect_kind("removing", EffectOperation::Remove),
        Some(("removing", "remove_workspace"))
    );
    assert_eq!(effect_kind("preparing", EffectOperation::Remove), None);
    assert_eq!(effect_kind("preparing", EffectOperation::Other), None);
    assert_eq!(effect_generation(Some(7), 7), Some(7));
    assert_eq!(effect_generation(None, 7), None);
    assert_eq!(effect_generation(Some(0), 0), None);
    assert_eq!(effect_generation(Some(7), 8), None);
    assert_eq!(
        effect_runtime(Some(7), 7, Some("boot"), Some("home")),
        Some(EffectRuntime {
            generation: 7,
            boot: "boot",
            home: "home",
        })
    );
    assert_eq!(effect_runtime(Some(7), 7, Some(""), Some("home")), None);
    assert_eq!(effect_runtime(Some(7), 7, None, Some("home")), None);
    assert_eq!(effect_runtime::<&str>(Some(7), 7, Some("boot"), None), None);
    let target = doc! {"operation":"remove-workspace", "generation":7_i64};
    assert_eq!(
        effect_pin_filter(&target, OpExecPhase::Executing),
        doc! {"$or":[
            {"workspace_effect_target":{"$exists":false}, "$expr":{"$lt":[{"$toLong":"$$NOW"},"$op_lease.deadline_at_ms"]}},
            {"workspace_effect_target": &target},
        ]}
    );
    assert_eq!(
        effect_pin_filter(&target, OpExecPhase::FencingRollback),
        doc! {"workspace_effect_target":&target}
    );
}
