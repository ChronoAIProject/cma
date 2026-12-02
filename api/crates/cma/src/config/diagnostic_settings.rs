//! Configuration read before parsing the service settings.

use cma_effective_config::{
    Mode, Origin, ProcessEnv, Protected, ReadPhase, Recorder, Registry, Scope, Service, Setting,
};
use tracing_subscriber::EnvFilter;

cma_effective_config::settings! {
    DESCRIPTORS {
        pub(super) RUST_LOG: Protected = Setting::protected("RUST_LOG", Scope::Serve, ReadPhase::Startup);
    }
}

pub(crate) fn log_filter(default: &str) -> (EnvFilter, Origin) {
    let mut bootstrap = Recorder::new(
        Registry::new(Service::AgentManager, DESCRIPTORS),
        Mode::Execution,
    );
    let setting = &RUST_LOG;
    let raw = ProcessEnv::unicode().read(setting, &mut bootstrap);
    filter(raw, default)
}

fn filter(raw: Result<String, std::env::VarError>, default: &str) -> (EnvFilter, Origin) {
    // Match EnvFilter::try_from_env with the same strict builder. Only a
    // successful parse adopts the environment input, including an empty filter.
    if let Some(filter) = raw
        .ok()
        .and_then(|value| EnvFilter::builder().parse(value).ok())
    {
        (filter, Origin::Env)
    } else {
        (EnvFilter::new(default), Origin::Default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env::VarError;

    #[test]
    fn the_effective_source_follows_the_strict_filter_parser() {
        for (raw, expected, source) in [
            (Ok("off".into()), "off", Origin::Env),
            (Ok("".into()), "", Origin::Env),
            (Ok("=invalid".into()), "info", Origin::Default),
            (Err(VarError::NotPresent), "info", Origin::Default),
        ] {
            let (filter, actual) = filter(raw, "info");
            assert_eq!(filter.to_string(), expected);
            assert!(actual == source);
        }
    }
}
