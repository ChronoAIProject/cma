use std::{sync::Arc, time::Duration};

use serde_json::json;

use super::{deliver, http_calls, prefix, reconciled_pool, Fixture};
use crate::{
    agent_sandbox::native::pool::{NativePoolControlV2, PoolReflectorCache, PoolRemovalStatus},
    AdapterError,
};

#[tokio::test]
async fn cached_delete_conflicts_recheck_both_definition_kinds_before_retrying() {
    for pool_definition in [true, false] {
        for code in [409u16, 412u16] {
            for replaced in [false, true] {
                let fixture = Fixture::new().await;
                let (digest, binding) = reconciled_pool(&fixture, 'f').await;
                let handle = PoolReflectorCache::spawn(
                    fixture.kubernetes.clone(),
                    fixture.client.config.clone(),
                );
                let cache = Arc::new(handle.cache());
                assert!(cache.wait_initial_sync(Duration::from_secs(2)).await);
                let client = fixture.client.clone().with_reflector_cache(cache.clone());
                let pool_collection = format!("{}/sandboxwarmpools", prefix());
                let pool_path = format!("{pool_collection}/{}", binding.name);
                let template_path =
                    format!("{}/sandboxtemplates/{}", prefix(), binding.template_name);
                let (resource, name, path, uid, pending) = if pool_definition {
                    (
                        "sandboxwarmpools",
                        &binding.name,
                        &pool_path,
                        &binding.uid,
                        PoolRemovalStatus::PendingPoolDeletion,
                    )
                } else {
                    let removed = fixture
                        .state
                        .lock()
                        .unwrap()
                        .rows
                        .remove(&pool_path)
                        .unwrap();
                    deliver(
                        &fixture,
                        &cache,
                        &pool_collection,
                        json!({"type":"DELETED","object":removed}),
                        |cache| cache.saw_pool_removed(&binding.name, Some(&binding.uid)),
                    )
                    .await;
                    (
                        "sandboxtemplates",
                        &binding.template_name,
                        &template_path,
                        &binding.template_uid,
                        PoolRemovalStatus::PendingTemplateDeletion,
                    )
                };
                fixture.edit(resource, name, |row| {
                    row["metadata"]["resourceVersion"] = json!("987");
                    if replaced {
                        row["metadata"]["uid"] = json!("replacement");
                    }
                });
                let delete = format!("DELETE {path}");
                let read = format!("GET {path}");
                let reason = if code == 409 {
                    "Conflict"
                } else {
                    "PreconditionFailed"
                };
                {
                    let mut state = fixture.state.lock().unwrap();
                    state.calls.clear();
                    state.list_queries.clear();
                    state.write_replies.push_back((
                        delete.clone(),
                        code,
                        json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                            "reason":reason,"message":"stale cached precondition","code":code}),
                    ));
                }
                let result = client
                    .retire_pool_v2(&digest, Some(&binding.uid), Some(&binding.template_uid))
                    .await;
                if replaced {
                    assert_eq!(
                        result.unwrap_err(),
                        AdapterError::NativePoolBindingUidMismatch
                    );
                    assert_eq!(http_calls(&fixture), [delete.clone(), read.clone()]);
                    assert_eq!(
                        fixture.row(resource, name)["metadata"]["uid"],
                        "replacement"
                    );
                } else {
                    assert_eq!(result.unwrap(), pending);
                    assert_eq!(http_calls(&fixture), [delete.clone(), read, delete.clone()]);
                }
                {
                    let state = fixture.state.lock().unwrap();
                    assert!(state.list_queries.is_empty());
                    let writes: Vec<_> = state
                        .calls
                        .iter()
                        .filter(|(call, _)| call == &delete)
                        .map(|(_, body)| body)
                        .collect();
                    assert_eq!(
                        writes[0],
                        &json!({
                            "propagationPolicy":"Foreground","preconditions":{"uid":uid}
                        })
                    );
                    if !replaced {
                        assert_eq!(
                            writes[1],
                            &json!({
                                "propagationPolicy":"Foreground",
                                "preconditions":{"uid":uid,"resourceVersion":"987"}
                            })
                        );
                    }
                }
                handle.shutdown();
            }
        }
    }
}
