//! Describe inputs outside the observed startup parser.

use cma_effective_config::{Protected, ReadPhase, Reason, Scope, SecretSlot, Setting};

cma_effective_config::settings! {
    DESCRIPTORS {
        HOSTNAME: Protected = Setting::protected("HOSTNAME", Scope::Serve, ReadPhase::Deferred).deferred(Reason::RequestRead);
        pub(super) MONGO_DIAGNOSTICS: bool = Setting::boolean("CHRONO_MONGO_DIAGNOSTICS_ENABLED", Scope::Serve, ReadPhase::Conditional);
        pub(super) OWNERSHIP_DIAGNOSTICS: bool = Setting::boolean("CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED", Scope::Execution, ReadPhase::Conditional);
        pub(super) PROOF_SIGNING_KEY: Protected = Setting::protected("CHRONO_RUNTIME_POINTER_PROOF_SIGNING_KEY", Scope::Execution, ReadPhase::Conditional);
        pub(super) PROOF_REPOSITORY: Protected = Setting::protected("CHRONO_RUNTIME_POINTER_GITHUB_REPOSITORY_ID", Scope::Execution, ReadPhase::Conditional);
        pub(super) DEPLOYMENT_ENVIRONMENT: Protected = Setting::protected("CHRONO_ENVIRONMENT", Scope::Serve, ReadPhase::Conditional);
        pub(super) BUILD_DIGEST: Protected = Setting::protected("CHRONO_AM_BUILD_DIGEST", Scope::Execution, ReadPhase::Conditional);
        pub(super) POD_UID: Protected = Setting::protected("CHRONO_AM_POD_UID", Scope::Execution, ReadPhase::Conditional);
        pub(super) FUNDING_TOKEN: SecretSlot = Setting::secret_slot("producer.funding.credential", Scope::Execution, ReadPhase::Deferred).deferred(Reason::RequestRead);
        pub(super) USAGE_TOKEN: SecretSlot = Setting::secret_slot("producer.usage.credential", Scope::Execution, ReadPhase::Deferred).deferred(Reason::RequestRead);
        pub(super) USAGE_CLIENT_ID: SecretSlot = Setting::secret_slot("producer.usage.client_id", Scope::Execution, ReadPhase::Conditional);
        pub(super) TRANSCRIPT_FALLBACK: bool = Setting::boolean("agent.transcript.env_fallback", Scope::Execution, ReadPhase::Deferred).deferred(Reason::RequestRead).as_effect().with_dependencies(&["CHRONO_AGENT_TRANSCRIPT_BOUNDED_READS_ENABLED"]);
        pub(super) USAGE_CLIENT_SECRET: SecretSlot = Setting::secret_slot("producer.usage.client_secret", Scope::Execution, ReadPhase::Conditional);
    }
}
