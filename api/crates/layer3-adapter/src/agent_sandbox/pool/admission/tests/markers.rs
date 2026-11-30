use super::*;
use crate::agent_sandbox::DISPATCH_MARKER_ANNOTATION;

#[tokio::test]
async fn atomic_markers_match_journal_and_lost_write_remains_held() {
    let fixture = Fixture::new().await;
    let admission = Arc::new(Admission::default());
    admission.marker_enabled.store(true, Ordering::Relaxed);
    let pools = auditable_client(&fixture, &admission);
    {
        let mut state = fixture.state.lock().unwrap();
        state.list_replies.push_back((
            200,
            serde_json::json!({
                "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
                "kind": "SandboxTemplateList",
                "metadata": {"resourceVersion": "offline-before-create"},
                "items": [],
            }),
        ));
        state
            .timeout_after_write
            .push(format!("POST {}/sandboxtemplates", prefix()));
    }
    pools.configure(&spec(), 0).await.unwrap();

    let rows = fixture.state.lock().unwrap();
    let writes: Vec<_> = rows
        .calls
        .iter()
        .filter(|(call, _)| call.starts_with("POST "))
        .collect();
    assert_eq!(writes.len(), 2);
    let markers = admission.markers.lock().unwrap();
    assert_eq!(markers.len(), 2);
    assert_ne!(markers[0].0, markers[1].0);
    for ((_, body), (marker, checkpoint)) in writes.into_iter().zip(markers.iter()) {
        assert_eq!(
            body["metadata"]["annotations"][DISPATCH_MARKER_ANNOTATION],
            *marker
        );
        assert!(!checkpoint.is_empty() && checkpoint != "0");
    }
    assert!(admission.released().is_empty());
}

#[tokio::test]
async fn marked_patch_uses_the_exact_cas_checkpoint() {
    let fixture = Fixture::new().await;
    let binding = fixture.client.configure(&spec(), 0).await.unwrap().binding;
    let admission = Arc::new(Admission::default());
    admission.marker_enabled.store(true, Ordering::Relaxed);
    let pools = auditable_client(&fixture, &admission);
    let patch = format!("PATCH {}/sandboxwarmpools/{}", prefix(), binding.name);
    fixture
        .state
        .lock()
        .unwrap()
        .timeout_after_write
        .push(patch.clone());
    let target = NativePoolTarget {
        target_id: format!("wp_{}", "a".repeat(64)),
        revision: 1,
        replicas: 0,
    };
    pools.resize_fenced(&binding, &target).await.unwrap();

    let rows = fixture.state.lock().unwrap();
    let (_, body) = rows.calls.iter().find(|(call, _)| *call == patch).unwrap();
    let markers = admission.markers.lock().unwrap();
    let [(id, checkpoint)] = markers.as_slice() else {
        panic!("expected exactly one stored dispatch marker");
    };
    assert_eq!(body["metadata"]["resourceVersion"], *checkpoint);
    assert_eq!(
        body["metadata"]["annotations"][DISPATCH_MARKER_ANNOTATION],
        *id
    );
    assert!(admission.released().is_empty());
}
