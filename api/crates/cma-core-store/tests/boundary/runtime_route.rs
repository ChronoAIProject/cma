use cma_core_store::sandbox_storage::runtime_route::rules::{
    allocation_backend, allocation_choice, backend_label, recorded_backend, runtime_backend,
    stored_generation, Backend, AGENT_SANDBOX_ID,
};

#[test]
fn each_choice_has_one_provider_and_one_label() {
    for (choice, backend, label) in [
        (true, Backend::AgentSandbox, "agent-sandbox"),
        (false, Backend::Opensandbox, "opensandbox"),
    ] {
        assert_eq!(allocation_backend(choice), backend);
        assert_eq!(backend_label(backend), label);
        assert_eq!(recorded_backend(Some(label)), Some(backend));
    }
}

#[test]
fn only_the_two_recorded_labels_name_a_provider() {
    for label in [
        None,
        Some(""),
        Some("AGENT-SANDBOX"),
        Some("agent-sandbox:"),
        Some("opensandbox "),
    ] {
        assert_eq!(recorded_backend(label), None);
    }
}

#[test]
fn a_generation_outside_the_stored_width_is_refused() {
    assert_eq!(stored_generation(0), Some(0));
    assert_eq!(stored_generation(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(stored_generation(i64::MAX as u64 + 1), None);
    assert_eq!(stored_generation(u64::MAX), None);
}

#[test]
fn only_the_exact_first_bytes_name_agent_sandbox() {
    assert_eq!(&AGENT_SANDBOX_ID, b"agent-sandbox:");
    for (runtime_id, backend) in [
        ("agent-sandbox:", Backend::AgentSandbox),
        ("agent-sandbox:claim-1", Backend::AgentSandbox),
        ("agent-sandbox:é", Backend::AgentSandbox),
        ("", Backend::Opensandbox),
        ("agent-sandbox", Backend::Opensandbox),
        ("agent-sandbox-1", Backend::Opensandbox),
        ("Agent-sandbox:claim-1", Backend::Opensandbox),
        ("agent-sandboX:claim-1", Backend::Opensandbox),
        (" agent-sandbox:claim-1", Backend::Opensandbox),
        ("claim-1:agent-sandbox:", Backend::Opensandbox),
        ("agent-sandböx:claim-1", Backend::Opensandbox),
    ] {
        assert_eq!(runtime_backend(runtime_id), backend, "{runtime_id}");
        assert_eq!(
            Backend::from_runtime_id(runtime_id),
            backend,
            "{runtime_id}"
        );
        // The former comparison of the product.
        let former = runtime_id.starts_with("agent-sandbox:");
        assert_eq!(backend.is_agent_sandbox(), former, "{runtime_id}");
    }
}

#[test]
fn each_provider_stands_for_the_choice_that_selects_it() {
    assert!(allocation_choice(Backend::AgentSandbox));
    assert!(!allocation_choice(Backend::Opensandbox));
    for choice in [true, false] {
        let backend = Backend::from_allocation_choice(choice);
        assert_eq!(backend.is_agent_sandbox(), choice);
    }
}
