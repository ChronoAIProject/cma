use cma_core_store::agent_capacity_recovery::carrier_key::recovery_carrier_key_matches;

#[test]
fn carrier_key_requires_original_prefix_and_exact_lowercase_suffix() {
    let digest = "a1".repeat(32);
    assert!(recovery_carrier_key_matches(
        format!("capacity-recovery:{digest}").as_bytes()
    ));
    for invalid in [
        format!("capacitx-recovery:{digest}"),
        format!("capacity-recovery{digest}"),
        format!("capacity-recovery:{digest}0"),
        format!("capacity-recovery:{}", &digest[1..]),
        format!("capacity-recovery:{}", digest.to_uppercase()),
        format!("capacity-recovery:{}", "é".repeat(32)),
    ] {
        assert!(!recovery_carrier_key_matches(invalid.as_bytes()));
    }
}
