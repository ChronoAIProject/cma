use super::*;

pub(super) fn handle() -> RuntimeHandle {
    RuntimeHandle::new("agent-sandbox:claimed:sandbox-uid")
}

pub(super) fn object(name: &str) -> Value {
    json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":name,"namespace":"fixture","uid":sandbox_uid(name),"resourceVersion":"7","generation":1,
            "labels":{"cma/control-plane":"fixture"}, "annotations":{"cma/runtime-generation":"1"}},
        "status":{"conditions":[{"type":"Ready","status":"True","observedGeneration":1}]}})
}
pub(super) fn sandbox_uid(name: &str) -> String {
    if name == "claimed" {
        "sandbox-uid".into()
    } else {
        format!("{name}-uid")
    }
}
pub(super) fn name_hash(name: &str) -> String {
    let hash = name.bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    format!("{hash:08x}")
}
pub(super) fn pod(state: &State, name: &str) -> Value {
    let mut pod = json!({
        "apiVersion":"v1","kind":"Pod",
        "metadata":{"name":format!("{name}-pod"),"namespace":"fixture","uid":if state.replaced.load(Ordering::SeqCst) {"replacement-pod"} else {"original-pod"},
            "labels":{"cma/control-plane":"fixture","agents.x-k8s.io/sandbox-name-hash":name_hash(name)},
            "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":name,
                "uid":if state.wrong_owner.load(Ordering::SeqCst) {"foreign-owner".to_string()} else {sandbox_uid(name)},"controller":true}]},
        "status":{"phase":"Running","podIP":"10.0.0.1","conditions":[{"type":"Ready","status":"True"}],
        "containerStatuses":[{"name":"runtime","image":"runtime","imageID":"sha256:runtime","ready":true,
            "restartCount":if state.restarted.load(Ordering::SeqCst) {1} else {0},
            "containerID":if state.missing_incarnation.load(Ordering::SeqCst) {""} else if state.restarted.load(Ordering::SeqCst) {"containerd://replacement"} else {"containerd://original"},
            "state":{"running":{}}}]}});
    if state.retained_evidence.load(Ordering::SeqCst) {
        pod["spec"] = json!({"containers":[{"name":"runtime"}]});
        let container = &mut pod["status"]["containerStatuses"][0];
        container["imageID"] = json!(format!("containerd://sha256:{}", "c".repeat(64)));
        container["state"]["running"]["startedAt"] = json!("2026-09-05T00:00:00Z");
    }
    pod
}
pub(super) fn pods(state: &State, name: &str) -> Value {
    let mut items = vec![pod(state, name)];
    if state.duplicate_owned_pod.load(Ordering::SeqCst) {
        let mut second = pod(state, name);
        second["metadata"]["name"] = json!(format!("{name}-pod-2"));
        second["metadata"]["uid"] = json!("second-owned-pod");
        second["status"]["podIP"] = json!("10.0.0.2");
        items.push(second);
    }
    json!({"apiVersion":"v1","kind":"PodList","metadata":{"resourceVersion":"8"},"items":items})
}
