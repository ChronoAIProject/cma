use std::time::Instant;

use cma_effective_config::{
    readback::{load_gate, ReadbackProcess},
    ReadPhase, Scope as SettingScope, Service, Setting,
};
use cma_runtime_policy::Scope;

cma_effective_config::settings! {
    READBACK_GATES {
        CMAEG_EFFECTIVE_CONFIG_READBACK_ENABLED: bool = Setting::boolean(
            "CMAEG_EFFECTIVE_CONFIG_READBACK_ENABLED", SettingScope::Serve, ReadPhase::Startup
        );
    }
}

pub(crate) fn configure(started: Instant) -> Result<Option<ReadbackProcess>, &'static str> {
    load_gate(
        Service::EventGateway,
        &CMAEG_EFFECTIVE_CONFIG_READBACK_ENABLED,
        READBACK_GATES,
    )
    .map(|enabled| enabled.then(|| ReadbackProcess::new(Scope::EventGateway, started)))
    .ok_or("CMAEG_EFFECTIVE_CONFIG_READBACK_ENABLED must be true or false")
}

pub(crate) struct SnapshotResponse;

impl utoipa::ToSchema for SnapshotResponse {}

impl utoipa::PartialSchema for SnapshotResponse {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        use utoipa::openapi::schema::{ObjectBuilder, Type};

        let mut readback = ObjectBuilder::new().description(Some(
            "When enabled, reports one captured runtime policy alongside the frozen startup snapshot.",
        ));
        for (key, kind, description) in [
            ("catalog_version", Type::Integer, "Version of the readback catalog."),
            ("catalog_digest", Type::String, "Digest of the scoped catalog."),
            ("process_instance", Type::String, "Opaque incarnation allocated during process startup."),
            ("startup_snapshot_id", Type::String, "Identity of the original startup snapshot."),
            ("observed_at", Type::String, "Request observation time in RFC 3339."),
            ("process_uptime_ms", Type::Integer, "Monotonic process uptime in milliseconds."),
            ("deployment", Type::Object, "Deployment generation and binding. Without attestation, generation is null and binding is unknown."),
            ("startup", Type::Object, "Original effective hash, capture time, and startup coverage."),
            ("runtime", Type::Object, "Source, snapshot version, freshness, source age, observation time, effective digest, and consumed values. Admission decisions can deny a new send even when the stored value is true."),
            ("coverage", Type::Object, "Complete and unknown runtime keys with reason codes."),
        ] {
            readback = readback.required(key).property(
                key,
                ObjectBuilder::new().schema_type(kind).description(Some(description)),
            );
        }
        ObjectBuilder::new()
            .schema_type(Type::Object)
            .description(Some("Version 1 startup configuration"))
            .property("readback_v1", readback)
            .into()
    }
}
