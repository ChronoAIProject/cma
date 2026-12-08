//! Test controls on the pool API fixture: lost writes, response gates and row edits.
use serde_json::{json, Value};
use std::sync::Arc;

use super::{not_found, prefix, Fixture, ResponseGate, State};

pub(super) fn resource_prefix(resource: &str) -> &'static str {
    if resource == "sandboxes" {
        "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test"
    } else {
        prefix()
    }
}

pub(super) fn discovery_response(path: &str) -> Option<(u16, Value)> {
    match path {
        "/version" => Some((
            200,
            json!({
                "major": "1",
                "minor": "31",
                "gitVersion": "v1.31.0-fixture",
                "gitCommit": "fixture",
                "gitTreeState": "clean",
                "buildDate": "2026-01-01T00:00:00Z",
                "goVersion": "go1.23.0",
                "compiler": "gc",
                "platform": "linux/amd64"
            }),
        )),
        "/apis/agents.x-k8s.io/v1beta1" => Some((
            200,
            json!({
                "kind": "APIResourceList",
                "apiVersion": "v1",
                "groupVersion": "agents.x-k8s.io/v1beta1",
                "resources": [{
                    "name": "sandboxes",
                    "singularName": "sandbox",
                    "namespaced": true,
                    "kind": "Sandbox",
                    "verbs": ["get", "create", "patch", "delete"]
                }]
            }),
        )),
        "/apis/extensions.agents.x-k8s.io/v1beta1" => Some((
            200,
            json!({
                "kind": "APIResourceList",
                "apiVersion": "v1",
                "groupVersion": "extensions.agents.x-k8s.io/v1beta1",
                "resources": [
                    {
                        "name": "sandboxclaims",
                        "singularName": "sandboxclaim",
                        "namespaced": true,
                        "kind": "SandboxClaim",
                        "verbs": ["get", "create", "patch", "delete", "watch"]
                    },
                    {
                        "name": "sandboxwarmpools",
                        "singularName": "sandboxwarmpool",
                        "namespaced": true,
                        "kind": "SandboxWarmPool",
                        "verbs": ["get", "list", "watch", "create", "patch", "delete"]
                    },
                    {
                        "name": "sandboxtemplates",
                        "singularName": "sandboxtemplate",
                        "namespaced": true,
                        "kind": "SandboxTemplate",
                        "verbs": ["get", "list", "watch", "create", "patch", "delete"]
                    }
                ]
            }),
        )),
        _ => None,
    }
}

pub(super) fn intercept_get(path: &str, reject_forbidden_lists: bool) -> Option<(u16, Value)> {
    if let Some(reply) = discovery_response(path) {
        return Some(reply);
    }
    if reject_forbidden_lists && is_forbidden_list_path(path) {
        return Some(forbidden_list_response(path));
    }
    None
}

fn is_forbidden_list_path(path: &str) -> bool {
    path == format!("{}/sandboxclaims", prefix())
        || path == "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes"
        || path == "/api/v1/namespaces/cma-test/pods"
        || path == "/api/v1/namespaces/cma-test/persistentvolumeclaims"
}

fn forbidden_list_response(path: &str) -> (u16, Value) {
    (
        403,
        json!({
            "apiVersion": "v1",
            "kind": "Status",
            "status": "Failure",
            "reason": "Forbidden",
            "message": format!("forbidden AM collection LIST on {path}"),
            "code": 403,
        }),
    )
}

impl Fixture {
    pub fn reject_forbidden_lists(&self) {
        self.state.lock().unwrap().reject_forbidden_lists = true;
    }

    pub fn lost(&self, method: &str, resource: &str) {
        self.state.lock().unwrap().lose.push(format!(
            "{method} {}/{}",
            resource_prefix(resource),
            resource
        ));
    }

    pub fn gate(&self, call: String, after_call: Option<String>) -> ResponseGate {
        let gate = ResponseGate {
            call,
            after_call,
            entered: Arc::default(),
            release: Arc::default(),
            disconnect: Arc::default(),
        };
        self.state
            .lock()
            .unwrap()
            .response_gates
            .push_back(gate.clone());
        gate
    }

    pub fn edit(&self, resource: &str, name: &str, mutate: impl FnOnce(&mut Value)) {
        let mut state = self.state.lock().unwrap();
        mutate(
            state
                .rows
                .get_mut(&format!("{}/{resource}/{name}", resource_prefix(resource)))
                .unwrap(),
        );
    }

    pub fn row(&self, resource: &str, name: &str) -> Value {
        self.state.lock().unwrap().rows[&format!("{}/{resource}/{name}", resource_prefix(resource))]
            .clone()
    }
}

pub(super) fn handle_delete(
    state: &mut State,
    path: &str,
    call: &str,
    body: &Value,
    conflict: &Value,
    lost: bool,
) -> Result<(u16, Value), (u16, Value, bool)> {
    let Some(current) = state.rows.get(path) else {
        return Err((404, not_found(path), lost));
    };
    if path.contains("/pods/") {
        assert!(
            !body["preconditions"]["uid"].is_null() && body["gracePeriodSeconds"].is_null(),
            "Pod DELETE requires UID precondition and graceful termination"
        );
    } else if path.starts_with(&format!("{}/sandboxwarmpools/", prefix()))
        || path.starts_with(&format!("{}/sandboxtemplates/", prefix()))
    {
        assert!(
            !body["preconditions"]["uid"].is_null(),
            "WarmPool/Template DELETE requires UID precondition"
        );
    } else {
        assert!(
            !body["preconditions"]["uid"].is_null()
                && !body["preconditions"]["resourceVersion"].is_null(),
            "DELETE requires UID and resourceVersion preconditions"
        );
    }
    if path.starts_with(&format!("{}/sandboxwarmpools/", prefix())) {
        assert!(matches!(
            body["propagationPolicy"].as_str(),
            Some("Foreground" | "Orphan")
        ));
    } else if path.starts_with(prefix()) {
        assert_eq!(body["propagationPolicy"], "Foreground");
    }
    if let Some(index) = state
        .precondition_failed
        .iter()
        .position(|pending| pending.as_str() == call)
    {
        state.precondition_failed.remove(index);
        state.version += 1;
        let version = state.version.to_string();
        state.rows.get_mut(path).unwrap()["metadata"]["resourceVersion"] = json!(version);
        return Err((
            412,
            json!({"apiVersion":"v1","kind":"Status","status":"Failure","reason":"PreconditionFailed","message":"precondition failed","code":412}),
            false,
        ));
    }
    if body["preconditions"]["uid"] != current["metadata"]["uid"]
        || (!body["preconditions"]["resourceVersion"].is_null()
            && body["preconditions"]["resourceVersion"] != current["metadata"]["resourceVersion"])
    {
        return Err((409, conflict.clone(), false));
    }
    if let Some(index) = state
        .conflict
        .iter()
        .position(|pending| pending.as_str() == call)
    {
        state.conflict.remove(index);
        state.version += 1;
        let version = state.version.to_string();
        state.rows.get_mut(path).unwrap()["metadata"]["resourceVersion"] = json!(version);
        return Err((409, conflict.clone(), false));
    }
    state.rows.remove(path);
    Ok((
        200,
        json!({"apiVersion":"v1","kind":"Status","status":"Success"}),
    ))
}
