//! Observe composition-time inputs at their original read sites.

use std::{
    env::VarError,
    sync::{Arc, Mutex},
};

use cma_effective_config::{
    Mode, Origin, ProcessEnv, Protected, ReadPhase, Reason, Recorder, Scope, SecretSlot, Setting,
    State,
};

use super::{registry, standalone_origin};

type Pending = Arc<Mutex<Option<Recorder>>>;

tokio::task_local! {
    pub(crate) static STARTUP: Pending;
}

cma_effective_config::settings! {
    DESCRIPTORS {
        pub(crate) MONGO_DIAGNOSTICS: bool = Setting::boolean("CHRONO_MONGO_DIAGNOSTICS_ENABLED", Scope::Serve, ReadPhase::Conditional);
        pub(crate) OWNERSHIP_DIAGNOSTICS: bool = Setting::boolean("CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED", Scope::Execution, ReadPhase::Conditional);
        pub(crate) PROOF_SIGNING_KEY: Protected = Setting::protected("CHRONO_RUNTIME_POINTER_PROOF_SIGNING_KEY", Scope::Execution, ReadPhase::Conditional);
        pub(crate) PROOF_REPOSITORY: Protected = Setting::protected("CHRONO_RUNTIME_POINTER_GITHUB_REPOSITORY_ID", Scope::Execution, ReadPhase::Conditional);
        pub(crate) DEPLOYMENT_ENVIRONMENT: Protected = Setting::protected("CHRONO_ENVIRONMENT", Scope::Serve, ReadPhase::Conditional);
        pub(crate) BUILD_DIGEST: Protected = Setting::protected("CHRONO_AM_BUILD_DIGEST", Scope::Execution, ReadPhase::Conditional);
        pub(crate) POD_UID: Protected = Setting::protected("CHRONO_AM_POD_UID", Scope::Execution, ReadPhase::Conditional);
        pub(crate) FUNDING_TOKEN: SecretSlot = Setting::secret_slot("producer.funding.credential", Scope::Execution, ReadPhase::Deferred).deferred(Reason::RequestRead);
        pub(crate) USAGE_TOKEN: SecretSlot = Setting::secret_slot("producer.usage.credential", Scope::Execution, ReadPhase::Deferred).deferred(Reason::RequestRead);
        pub(crate) USAGE_CLIENT_ID: SecretSlot = Setting::secret_slot("producer.usage.client_id", Scope::Execution, ReadPhase::Conditional);
        pub(super) TRANSCRIPT_FALLBACK: bool = Setting::boolean("agent.transcript.env_fallback", Scope::Execution, ReadPhase::Deferred).deferred(Reason::RequestRead).as_effect().with_dependencies(&["CHRONO_AGENT_TRANSCRIPT_BOUNDED_READS_ENABLED"]);
        pub(crate) USAGE_CLIENT_SECRET: SecretSlot = Setting::secret_slot("producer.usage.client_secret", Scope::Execution, ReadPhase::Conditional);
    }
}

pub(super) fn initialize(recorder: &mut Recorder) {
    let skip = State::NotApplicable(Reason::ConditionDisabled);
    for setting in [&MONGO_DIAGNOSTICS, &OWNERSHIP_DIAGNOSTICS] {
        recorder.mark(setting, skip);
    }
    for setting in [
        &PROOF_SIGNING_KEY,
        &PROOF_REPOSITORY,
        &BUILD_DIGEST,
        &POD_UID,
    ] {
        recorder.mark(setting, skip);
    }
    for setting in [&USAGE_CLIENT_ID, &USAGE_CLIENT_SECRET] {
        recorder.mark(setting, skip);
    }
}

fn with_recorder<R>(read: impl FnOnce(&mut Recorder) -> R) -> R {
    let mut read = Some(read);
    if let Ok(Some(result)) = STARTUP.try_with(|pending| {
        let mut pending = pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending
            .as_mut()
            .map(|recorder| read.take().unwrap()(recorder))
    }) {
        return result;
    }
    read.unwrap()(&mut Recorder::new(registry(), Mode::OperatorCommand))
}

pub(crate) fn protected(setting: &'static Setting<Protected>) -> Result<String, VarError> {
    with_recorder(|recorder| {
        let value = ProcessEnv::unicode().read(setting, recorder);
        recorder.observe_secret(setting, standalone_origin(value.is_ok()));
        value
    })
}

pub(crate) fn flag<R>(
    setting: &'static Setting<bool>,
    parse: impl FnOnce(Result<String, VarError>) -> R,
    projection: impl FnOnce(&R) -> Option<bool>,
) -> R {
    with_recorder(|recorder| {
        let value = ProcessEnv::unicode().read(setting, recorder);
        let source = match value.as_deref() {
            Ok("true" | "false") => Origin::Env,
            _ => Origin::Default,
        };
        let parsed = parse(value);
        if let Some(value) = projection(&parsed) {
            recorder.resolve(setting, value, source);
        }
        parsed
    })
}

pub(crate) fn credential(
    slot: &'static Setting<SecretSlot>,
    name: &str,
) -> Result<String, VarError> {
    with_recorder(|recorder| {
        let value = ProcessEnv::unicode().dynamic_secret(slot, name, recorder);
        recorder.observe_dynamic_secret(slot, standalone_origin(value.is_ok()));
        value
    })
}

pub(crate) fn transcript_fallback() -> bool {
    flag(
        &super::flags::CHRONO_AGENT_TRANSCRIPT_BOUNDED_READS_ENABLED,
        |value| value.as_deref() == Ok("true"),
        |parsed| Some(*parsed),
    )
}
