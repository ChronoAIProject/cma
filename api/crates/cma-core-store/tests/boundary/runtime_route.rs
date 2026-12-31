use cma_core_store::sandbox_storage::runtime_route::rules::{
    allocation_backend, backend_label, recorded_backend, stored_generation, Backend,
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
