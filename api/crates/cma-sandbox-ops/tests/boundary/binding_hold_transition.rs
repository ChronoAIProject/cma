use cma_sandbox_ops::reconciliation_binding_holds::BindingHolds;

#[test]
fn retirement_preserves_foreign_and_unresolved_aliases() {
    use cma_sandbox_ops::operation_rules::{binding_alias_member, binding_alias_subset};
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (sandbox, _) = super::runtime_authority_fixture();
    let foreign = RuntimeObservation {
        sandbox_id: "foreign".into(),
        generation: 9,
        handle: RuntimeHandle::new(sandbox.runtime.as_ref().unwrap().runtime_id.as_str()),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    let holds = BindingHolds::default();
    holds
        .begin(&sandbox, std::slice::from_ref(&foreign))
        .unwrap()
        .raced();
    assert!(holds.contains("foreign"));
    assert!(!holds.retire_obsolete(&sandbox));
    assert!(holds.contains("foreign"));

    let holds = BindingHolds::default();
    holds.begin(&sandbox, &[]).unwrap().raced();
    assert!(holds.retire_obsolete(&sandbox));
    assert!(!holds.contains(sandbox.id.as_str()));

    assert!(binding_alias_member(&["wanted"], "wanted"));
    assert!(!binding_alias_member(&[], "wanted"));
    assert!(binding_alias_subset(&["wanted"], &["wanted", "another"]));
    assert!(!binding_alias_subset(&["wanted", "another"], &["wanted"]));
}

#[test]
fn own_manual_hold_refuses_foreign_references() {
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (sandbox, _) = super::runtime_authority_fixture();
    let holds = BindingHolds::default();
    assert!(!holds.allows_manual_update(&sandbox.id));
    holds.begin(&sandbox, &[]).unwrap().revision_raced();
    assert!(holds.has_own_hold_only(&sandbox.id));
    assert!(holds.allows_manual_update(&sandbox.id));

    let mut foreign = sandbox.clone();
    foreign.id = layer2_core::SandboxId("foreign-sandbox".into());
    foreign.lifecycle.home = None;
    let alias = RuntimeObservation {
        sandbox_id: sandbox.id.to_string(),
        handle: RuntimeHandle::new(foreign.runtime.as_ref().unwrap().runtime_id.as_str()),
        generation: 7,
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    holds.begin(&foreign, &[alias]).unwrap().revision_raced();
    assert!(!holds.has_own_hold_only(&sandbox.id));
    assert!(!holds.allows_manual_update(&sandbox.id));
}

#[test]
fn inventory_observation_updates_only_the_exact_existing_hold() {
    use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

    let (sandbox, _) = super::runtime_authority_fixture();
    let mut other = sandbox.clone();
    other.id = layer2_core::SandboxId("other-hold".into());
    other.runtime.as_mut().unwrap().runtime_id = "other-runtime".into();
    other.lifecycle.home = None;
    let runtime = RuntimeObservation {
        sandbox_id: "inventory-alias".into(),
        generation: 9,
        handle: RuntimeHandle::new(sandbox.runtime.as_ref().unwrap().runtime_id.as_str()),
        image_sha256: String::new(),
        spec_fingerprint: String::new(),
        runtime_contract: String::new(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    };
    let holds = BindingHolds::default();
    let other_attempt = holds.begin(&other, &[]).unwrap();
    holds.observe_inventory(&sandbox, std::slice::from_ref(&runtime));
    assert!(!holds.contains("inventory-alias"));
    assert!(!holds.contains(sandbox.id.as_str()));

    let wanted = holds.begin(&sandbox, &[]).unwrap();
    holds.observe_inventory(&sandbox, &[runtime]);
    assert!(holds.contains("inventory-alias"));
    assert!(!holds.contains("inventory-alias-extra"));

    wanted.complete();
    assert!(!holds.contains("inventory-alias"));
    assert!(holds.contains(other.id.as_str()));
    other_attempt.complete();
}
