use cma_sandbox_domain::home_recovery_records::{SandboxHomeRecovery, SandboxRecoveryPause};

#[test]
fn retained_recovery_binds_home_generation_and_pause() {
    let mut recovery = SandboxHomeRecovery {
        home_identity: "home-one".into(),
        source_generation: 8,
        resume_pause: None,
    };
    assert!(recovery.source_matches("home-one"));
    assert!(!recovery.source_matches("home-One"));
    assert!(recovery.position_is_valid(8));
    assert!(!recovery.position_is_valid(7));
    assert!(recovery.position_is_valid(u64::MAX));

    recovery.source_generation = 0;
    assert!(!recovery.source_matches("home-one"));
    recovery.source_generation = 8;

    for (notice, valid) in [
        (None, true),
        (Some("recovering".into()), true),
        (Some("".into()), false),
        (Some(" \u{2003}".into()), false),
        (Some("paused\n".into()), false),
        (Some("é".repeat(256)), true),
        (Some("é".repeat(257)), false),
    ] {
        recovery.resume_pause = Some(SandboxRecoveryPause { notice });
        assert_eq!(recovery.position_is_valid(8), valid);
    }
}
