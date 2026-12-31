use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn key_name(key: RuntimeSwitchKey) -> &'static str {
    match key {
        RuntimeSwitchKey::ActivityReadSampling => "CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED",
        RuntimeSwitchKey::AgentFileReadTimings => "CHRONO_AGENT_FILE_READ_TIMINGS_ENABLED",
        RuntimeSwitchKey::ManagerContextDiagnostics => "CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED",
        RuntimeSwitchKey::ObservationOpenTrace => "CHRONO_OBSERVATION_OPEN_TRACE_ENABLED",
        RuntimeSwitchKey::ReadFrameBudget => "CHRONO_READ_FRAME_BUDGET_ENABLED",
        RuntimeSwitchKey::SandboxAgentProjection => "CHRONO_SANDBOX_AGENT_PROJECTION_ENABLED",
        RuntimeSwitchKey::SandboxBindingHoldMetrics => "CHRONO_SANDBOX_BINDING_HOLD_METRICS_ENABLED",
        RuntimeSwitchKey::SandboxDetailEnrichmentConcurrent => "CHRONO_SANDBOX_DETAIL_ENRICHMENT_CONCURRENT_ENABLED",
        RuntimeSwitchKey::SandboxDetailTimings => "CHRONO_SANDBOX_DETAIL_TIMINGS_ENABLED",
        RuntimeSwitchKey::SilentSignIn => "CHRONO_SILENT_SIGN_IN_ENABLED",
        RuntimeSwitchKey::GatewayContextDiagnostics => "CMAEG_CONTEXT_DIAGNOSTICS_ENABLED",
        RuntimeSwitchKey::OutboundMessages => "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED",
        RuntimeSwitchKey::RetiredContextRetry => "CMAEG_CONTEXT_RETRY_ENABLED",
    }
}

pub open spec fn key_description(key: RuntimeSwitchKey) -> &'static str {
    match key {
        RuntimeSwitchKey::ActivityReadSampling => "Sample successful operational reads.",
        RuntimeSwitchKey::AgentFileReadTimings => "Measure Agent file reads.",
        RuntimeSwitchKey::ManagerContextDiagnostics => "Record Agent Manager context diagnostics.",
        RuntimeSwitchKey::ObservationOpenTrace => "Trace observation startup.",
        RuntimeSwitchKey::ReadFrameBudget => "Apply bounded read frame admission.",
        RuntimeSwitchKey::SandboxAgentProjection => "Read Sandbox Agent detail through the projection.",
        RuntimeSwitchKey::SandboxBindingHoldMetrics => "Report Sandbox binding hold metrics.",
        RuntimeSwitchKey::SandboxDetailEnrichmentConcurrent => "Run independent Sandbox detail reads concurrently.",
        RuntimeSwitchKey::SandboxDetailTimings => "Measure Sandbox detail phases.",
        RuntimeSwitchKey::SilentSignIn => "Offer silent sign-in when permitted.",
        RuntimeSwitchKey::GatewayContextDiagnostics => "Record Event Gateway context diagnostics.",
        RuntimeSwitchKey::OutboundMessages => "Admit new outbound messages.",
        RuntimeSwitchKey::RetiredContextRetry => "Retained snapshot compatibility only.",
    }
}

pub open spec fn key_owner(key: RuntimeSwitchKey) -> Scope {
    if key is GatewayContextDiagnostics || key is OutboundMessages || key is RetiredContextRetry {
        Scope::EventGateway
    } else {
        Scope::AgentManager
    }
}

pub open spec fn catalog_row(key: RuntimeSwitchKey, row: SwitchSpec) -> bool {
    &&& row.name@ == key_name(key)@
    &&& row.description@ == key_description(key)@
    &&& row.owner == key_owner(key)
    &&& row.default == (key is SandboxDetailTimings || key is OutboundMessages)
    &&& row.failure == if key is OutboundMessages { FailurePolicy::DenyNewWhenStale }
        else { FailurePolicy::HoldLastValid }
}

pub open spec fn scope_includes_key(scope: Scope, key: RuntimeSwitchKey, included: bool) -> bool {
    included == (scope is AgentManager || key_owner(key) is EventGateway)
}

pub open spec fn active_key(key: RuntimeSwitchKey, active: bool) -> bool {
    active == !(key is RetiredContextRetry)
}

pub open spec fn catalog_order(left: RuntimeSwitchKey, right: RuntimeSwitchKey, order: std::cmp::Ordering) -> bool {
    crate::rules::key_order(key_name(left).spec_bytes(), key_name(right).spec_bytes(), order)
}

pub open spec fn active_catalog() -> Seq<RuntimeSwitchKey> {
    seq![
        RuntimeSwitchKey::ActivityReadSampling,
        RuntimeSwitchKey::AgentFileReadTimings,
        RuntimeSwitchKey::ManagerContextDiagnostics,
        RuntimeSwitchKey::ObservationOpenTrace,
        RuntimeSwitchKey::ReadFrameBudget,
        RuntimeSwitchKey::SandboxAgentProjection,
        RuntimeSwitchKey::SandboxBindingHoldMetrics,
        RuntimeSwitchKey::SandboxDetailEnrichmentConcurrent,
        RuntimeSwitchKey::SandboxDetailTimings,
        RuntimeSwitchKey::SilentSignIn,
        RuntimeSwitchKey::GatewayContextDiagnostics,
        RuntimeSwitchKey::OutboundMessages,
    ]
}

}
