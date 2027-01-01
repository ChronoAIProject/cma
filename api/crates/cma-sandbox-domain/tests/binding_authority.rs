use cma_sandbox_domain::binding::{
    authority_rules::{
        binding_credential_bytes_valid, binding_generation_is_current,
        binding_preparation_is_current, binding_preparation_window_valid,
        binding_replacement_is_eligible,
    },
    credential::ProvidedCredential,
    model::{BindingState, BindingWork},
};

#[test]
fn binding_authority_checks_exact_input_and_time() {
    assert!(binding_generation_is_current(7, None, false));
    assert!(binding_generation_is_current(7, Some(7), true));
    assert!(!binding_generation_is_current(7, None, true));
    assert!(!binding_generation_is_current(7, Some(6), false));
    assert!(binding_credential_bytes_valid(b"a"));
    assert!(binding_credential_bytes_valid(&vec![b'a'; 4096]));
    assert!(!binding_credential_bytes_valid(&vec![b'a'; 4097]));
    assert!(!binding_credential_bytes_valid(b""));
    assert!(!binding_credential_bytes_valid(b"one two"));
    assert!(!binding_credential_bytes_valid(b"one\x7ftwo"));
    let native = ProvidedCredential::new("é".into()).unwrap();
    assert_eq!(native.expose(), "é");
    assert_eq!(format!("{native:?}"), "ProvidedCredential(<redacted>)");
    assert!(ProvidedCredential::new("one\n".into()).is_err());
    assert!(binding_preparation_window_valid(1, 604801));
    assert!(!binding_preparation_window_valid(1, 604802));
    assert!(!binding_preparation_window_valid(0, 1));
    assert!(!binding_preparation_window_valid(i64::MIN, i64::MAX));
    assert!(binding_preparation_window_valid(i64::MAX - 1, i64::MAX));
    assert!(binding_preparation_is_current(1, 3, 1));
    assert!(binding_preparation_is_current(1, 3, 2));
    assert!(!binding_preparation_is_current(1, 3, 3));
    assert!(!binding_preparation_is_current(1, 3, 0));
}

#[test]
fn binding_replacement_requires_idle_settled_original() {
    use BindingState::{Failed, Provisioning, Ready, Retired};
    use BindingWork::{
        AwaitingCredential, DeliverCredential, Idle, ProvisionSandbox, ProvisionWorkspace,
        RetireCurrentConversations, RetireCurrentSandbox, RetirePreviousConversations,
        RetirePreviousSandbox,
    };

    for (state, settled) in [
        (Ready, true),
        (Failed { reason: "failed".into() }, true),
        (Provisioning, false),
        (Retired, false),
    ] {
        for (work, idle) in [
            (Idle, true),
            (AwaitingCredential, false),
            (DeliverCredential, false),
            (ProvisionSandbox, false),
            (ProvisionWorkspace, false),
            (RetireCurrentConversations, false),
            (RetireCurrentSandbox, false),
            (RetirePreviousConversations, false),
            (RetirePreviousSandbox, false),
        ] {
            for (agent, previous, environment, complete) in [
                (false, false, true, true),
                (true, false, true, false),
                (false, true, true, false),
                (false, false, false, false),
            ] {
                assert_eq!(
                    binding_replacement_is_eligible(&state, work, agent, previous, environment),
                    settled && idle && complete,
                    "{state:?} {work:?} {agent} {previous} {environment}",
                );
            }
        }
    }
}
