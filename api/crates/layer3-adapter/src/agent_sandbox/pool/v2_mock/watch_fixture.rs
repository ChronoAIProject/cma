use kube::ResourceExt;
use serde_json::json;

use super::super::{
    model, reflector_cache::RawWatchState, reflector_watch::build_projection, AgentSandboxConfig,
    NativePoolSpec,
};
use super::{CachedPoolView, MockNativePoolControlV2};

impl MockNativePoolControlV2 {
    /// Seed dispatch tracking from the production Watch projection of a terminating template.
    pub fn seed_watched_terminating_template(
        &self,
        config: &AgentSandboxConfig,
        spec: &NativePoolSpec,
    ) -> CachedPoolView {
        let mut template = model::template_v2(config, spec).unwrap();
        template.metadata.uid = Some("template-uid".into());
        template.metadata.resource_version = Some("1".into());
        template.metadata.deletion_timestamp =
            Some(serde_json::from_value(json!("2026-12-03T00:00:01Z")).unwrap());

        let mut pool = model::pool_with_fence(config, spec, &template, 2, 7).unwrap();
        pool.metadata.uid = Some("pool-uid".into());
        pool.metadata.resource_version = Some("1".into());
        pool.metadata.generation = Some(1);
        pool.data["status"] = json!({"observedGeneration": 1, "readyReplicas": 2});

        let raw = RawWatchState {
            pools: [(pool.name_any(), pool)].into(),
            templates: [(template.name_any(), template)].into(),
            ..RawWatchState::default()
        };
        let digest = model::digest(config, spec).unwrap();
        let view = build_projection(config, &raw)
            .pools
            .remove(&digest)
            .expect("verified pool remains observable when its template terminates");
        self.seed_pool(view.clone());
        view
    }
}
