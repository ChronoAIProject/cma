use super::{
    fixture::{prefix, Fixture},
    tests::spec,
    *,
};
use serde_json::json;

fn mark_ready(fixture: &Fixture, binding: &NativePoolBinding, count: u32) {
    fixture.edit("sandboxwarmpools", &binding.name, |row| {
        row["status"] = json!({
            "observedGeneration": row["metadata"]["generation"],
            "readyReplicas": count,
        });
    });
}

#[tokio::test]
async fn inventory_returns_healthy_pools_when_another_pool_is_terminating_missing_template_or_drifted(
) {
    for fault in ["terminating", "missing_template", "drifted", "corrupt"] {
        let fixture = Fixture::new().await;
        let broken = fixture.client.configure(&spec(), 1).await.unwrap().binding;
        let mut other = spec();
        other.cpu_millis += 250;
        let healthy = fixture.client.configure(&other, 2).await.unwrap().binding;
        mark_ready(&fixture, &healthy, 2);

        match fault {
            "terminating" => {
                fixture.edit("sandboxwarmpools", &broken.name, |row| {
                    row["metadata"]["deletionTimestamp"] = json!("2026-11-28T00:00:00Z");
                });
            }
            "missing_template" => {
                fixture.state.lock().unwrap().rows.remove(&format!(
                    "{}/sandboxtemplates/{}",
                    prefix(),
                    broken.template_name
                ));
            }
            "drifted" => {
                fixture.edit("sandboxtemplates", &broken.template_name, |row| {
                    row["spec"]["podTemplate"]["spec"]["containers"][0]["image"] =
                        json!("drifted:tag");
                });
            }
            _ => {
                fixture.edit("sandboxwarmpools", &broken.name, |row| {
                    row["metadata"]["annotations"][DEFINITION_ANNOTATION] = json!("{invalid");
                });
            }
        }

        let listed = fixture.client.inventory().await.unwrap();
        assert_eq!(listed.len(), 1, "{fault}");
        assert_eq!(listed[0].binding, healthy, "{fault}");
        assert_eq!(listed[0].ready_replicas, 2, "{fault}");
        assert!(listed[0].observed, "{fault}");
        assert_eq!(
            fixture.client.select(&other).await.unwrap(),
            Some(healthy),
            "{fault}"
        );
    }
}

#[tokio::test]
async fn inventory_still_fails_closed_on_template_api_server_errors() {
    let fixture = Fixture::new().await;
    let pool = fixture.client.configure(&spec(), 1).await.unwrap().binding;
    fixture.state.lock().unwrap().read_replies.push_back((
        format!("{}/sandboxtemplates/{}", prefix(), pool.template_name),
        500,
        json!({
            "apiVersion": "v1",
            "kind": "Status",
            "status": "Failure",
            "reason": "InternalError",
            "message": "api server unavailable",
            "code": 500,
        }),
    ));
    assert!(matches!(
        fixture.client.inventory().await,
        Err(crate::AdapterError::Unavailable(_))
    ));
}
