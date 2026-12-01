#[derive(Default)]
pub(in super::super) struct FixtureRecords {
    pub store: std::sync::OnceLock<
        std::sync::Arc<layer2_core::sandbox::store::InMemorySandboxStore>,
    >,
}

pub(in super::super) fn pod() -> layer3_adapter::RetirementPod {
    layer3_adapter::RetirementPod {
        uid: "fixture-original-pod".into(),
        container_id: Some("fixture-runtime-container".into()),
        restart_count: Some(0),
    }
}
