//! Test controls on the pool API fixture: lost writes, response gates and row edits.
use serde_json::{json, Value};
use std::sync::Arc;

use super::{prefix, Fixture, ResponseGate};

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

impl Fixture {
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
