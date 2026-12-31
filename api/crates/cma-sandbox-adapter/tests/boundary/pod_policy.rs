use cma_runtime_wire::provider_finality::provider_request_digest;
use cma_sandbox_adapter::native_pool_pod_policy::{
    policy_digest, NativeFsGroupChangePolicy, NativePoolPodPolicy,
};
use serde_json::json;

#[test]
fn native_pool_policy_keeps_the_four_serialization_shapes() {
    let spec = json!({"runtime_image":"runtime:fixture"});
    let network = json!({"ingress":[],"egress":[]});
    let fs = NativeFsGroupChangePolicy::OnRootMismatch;
    for (network, fs_group) in [
        (None, None),
        (Some(network.clone()), None),
        (None, Some(fs)),
        (Some(network), Some(fs)),
    ] {
        let policy = NativePoolPodPolicy {
            runtime_class: Some("fixture".into()),
            service_account: "runner".into(),
            image_pull_secrets: vec!["image-pull-config".into()],
            template_network_policy: network,
            fs_group_change_policy: fs_group,
        };
        let original = (
            "native-pool-v1",
            "fixture-namespace",
            "fixture-deployment",
            &policy.runtime_class,
            &policy.service_account,
            &policy.image_pull_secrets,
            &spec,
        );
        let expected = match (&policy.template_network_policy, fs_group) {
            (None, None) => provider_request_digest(&original),
            (Some(network), None) => {
                provider_request_digest(&("native-pool-v2", original, network))
            }
            (network, Some(fs_group)) => {
                provider_request_digest(&("native-pool-v3", original, network, fs_group))
            }
        };
        assert_eq!(
            policy_digest("fixture-namespace", "fixture-deployment", &policy, &spec).unwrap(),
            expected.unwrap(),
        );
        let persisted = serde_json::to_value(&policy).unwrap();
        assert_eq!(
            persisted.get("template_network_policy"),
            policy.template_network_policy.as_ref()
        );
        assert_eq!(
            persisted.get("fs_group_change_policy"),
            fs_group.map(|_| json!("OnRootMismatch")).as_ref()
        );
    }
}
