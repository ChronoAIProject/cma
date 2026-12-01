//! Request-time diagnostic metadata is separate from the startup snapshot.

use cma_effective_config::{
    Descriptor, Mode, ProcessEnv, Protected, ReadPhase, Reason, Recorder, Registry, Scope, Service,
    Setting,
};

cma_effective_config::settings! {
    DESCRIPTORS {
        HOSTNAME: Protected = Setting::protected("HOSTNAME", Scope::Serve, ReadPhase::Deferred)
            .deferred(Reason::RequestRead);
    }
}

pub fn diagnostic_settings() -> &'static [&'static Descriptor] {
    DESCRIPTORS
}

pub(super) fn instance_name() -> Result<String, std::env::VarError> {
    let mut recorder = Recorder::new(
        Registry::new(Service::AgentManager, DESCRIPTORS),
        Mode::Execution,
    );
    ProcessEnv::unicode().read(&HOSTNAME, &mut recorder)
}
