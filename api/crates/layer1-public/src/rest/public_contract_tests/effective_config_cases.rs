use std::sync::Arc;

use axum::Extension;
use cma_effective_config::{
    Mode, Recorder, Registry, Service, StartupMetadata, StartupSnapshotCell,
};
use layer2_core::{Authorization, Capability, SubjectId};

use super::Scenario;
use crate::{auth::EffectiveConfigRead, rest::admin::effective_config};

pub(super) fn scenario(name: &str) -> Option<Scenario> {
    let name = name.strip_prefix("effective_config_")?;
    let (authenticated, grant, ready) = match name {
        "ready" => (true, true, true),
        "anonymous" => (false, false, true),
        "ungranted" => (true, false, true),
        "unavailable" => (true, true, false),
        "readback_unavailable" => (true, true, true),
        _ => return None,
    };

    let reader = Arc::new(StartupSnapshotCell::new());
    if ready {
        let metadata =
            StartupMetadata::at("unknown", uuid::Uuid::nil(), std::time::UNIX_EPOCH.into())
                .unwrap();
        let snapshot = Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::Execution)
            .freeze(metadata)
            .unwrap();
        reader.install(snapshot).unwrap();
    }
    let mut router = if name == "readback_unavailable" {
        effective_config::router_with_readback(
            reader,
            effective_config::RuntimeReadback::new(
                cma_effective_config::readback::ReadbackProcess::new(
                    cma_runtime_policy::Scope::AgentManager,
                    std::time::Instant::now(),
                ),
                None,
            ),
        )
    } else {
        effective_config::router(reader)
    };
    const SUBJECT: &str = "operator-fixture";
    if grant {
        router = router.layer(Extension(EffectiveConfigRead::for_verified_subject(
            SubjectId::new(SUBJECT),
        )));
    }
    Some(Scenario {
        router,
        subject: authenticated.then_some(SUBJECT),
        authorization: Authorization::new([Capability::ConfigurePlatform]),
        symbols: Default::default(),
    })
}
