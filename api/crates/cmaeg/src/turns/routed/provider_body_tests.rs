use super::*;
use crate::turns::routed::test_support::{supported, Setup};
use cmaeg_core::profile::canonical_json;
use serde_json::json;

#[tokio::test]
async fn provider_body_preserves_canonical_bytes_for_optional_and_nested_fields() {
    let setup = Setup::new(supported()).await;
    let lease = setup.prepared().await;
    let original = setup.journal().body(&lease).await.unwrap();
    for generation in [None, Some(0), Some(u64::MAX)] {
        for binding in [false, true] {
            for input in [
                vec![],
                vec![json!({"z": 1, "a": {"d": 2, "b": 3}})],
                vec![
                    json!({"z":[{"z":1,"a":[null,true,"界"]}],"a":-3}),
                    json!(false),
                ],
            ] {
                let mut body = original.clone();
                body.binding_generation = generation;
                body.execution_binding = binding.then(|| {
                    crate::turns::execution_receipt::ExecutionCommandBinding::for_target(
                        &setup.plan,
                        setup.target(),
                    )
                });
                body.input = input;
                body.metadata = BTreeMap::from([
                    ("z".into(), "last".into()),
                    ("a".into(), "quoted\"\\\n".into()),
                ]);
                let mut expected = json!({
                    "conversation": body.conversation_id, "stream": true,
                    "input": body.input, "metadata": body.metadata,
                    "event_context": body.event_context,
                });
                if let Some(generation) = generation {
                    expected["binding_generation"] = generation.into();
                }
                if let Some(binding) = &body.execution_binding {
                    expected["execution_binding"] = json!(binding);
                }
                assert_eq!(body.provider_body(), canonical_json(expected).into_bytes());
            }
        }
    }
}
