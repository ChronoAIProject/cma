verus! {

pub open spec fn allocation_backend_rule(agent_sandbox: bool, backend: Backend) -> bool {
    agent_sandbox == (backend is AgentSandbox)
}

pub open spec fn backend_label_rule(backend: Backend, label: &str) -> bool {
    match backend {
        Backend::AgentSandbox => label@ == "agent-sandbox"@,
        Backend::Opensandbox => label@ == "opensandbox"@,
    }
}

pub open spec fn recorded_backend_rule(label: Option<&str>, backend: Option<Backend>) -> bool {
    match backend {
        Some(Backend::AgentSandbox) => label is Some && label->0@ == "agent-sandbox"@,
        Some(Backend::Opensandbox) => label is Some && label->0@ == "opensandbox"@,
        None => label is Some ==> label->0@ != "agent-sandbox"@ && label->0@ != "opensandbox"@,
    }
}

pub open spec fn stored_generation_rule(generation: u64, stored: Option<i64>) -> bool {
    match stored {
        Some(stored) => stored as int == generation as int,
        None => generation as int > i64::MAX as int,
    }
}

}
