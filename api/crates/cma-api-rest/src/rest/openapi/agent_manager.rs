//! Focused projection of the existing public API, with one interaction model.

mod contract;
pub use contract::{focused_document, focused_operations};

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

pub const HTTP_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];

/// Retain the selected operations and only their reachable schema components.
// Path and method selection use the proved rules. serde_json::Value traversal and BTreeSet reachability remain open.
pub fn project_agent_manager(mut document: Value, operations: &[(&str, &[&str])]) -> Value {
    let paths = document["paths"].as_object_mut().expect("OpenAPI paths");
    paths.retain(|path, _| crate::selected_path(path, operations));
    for (path, methods) in operations {
        let item = paths
            .get_mut(*path)
            .and_then(Value::as_object_mut)
            .expect("selected Agent Manager path exists in the public API");
        for method in *methods {
            assert!(
                item.contains_key(*method),
                "selected method exists: {method} {path}"
            );
        }
        item.retain(|key, _| crate::keep_path_item(key, HTTP_METHODS, methods));
    }
    document["info"]["title"] = json!("CMA Agent Manager API");
    document["info"]["description"] = json!(format!(
        "{DESCRIPTION}\n\n{}",
        super::composition::OWNER_LINKS
    ));
    document["servers"] = json!([{
        "url": "/", "description": "Current CMA origin; canonical operation paths remain /api/v1 and /api/v2"
    }]);
    prune_tags(&mut document);
    prune_components(&mut document);
    document
}

const DESCRIPTION: &str = r#"Authenticate direct requests with `Authorization: Bearer <credential>`.
Supported credentials include NyxID user access tokens and ordinary NyxID Agent Keys.
An ordinary NyxID Agent Key (`purpose=general`) needs CMA service access and the `proxy`
scope. Third-party apps obtain a user access token through Authorization Code with
PKCE (S256). Request only the CMA OAuth resource with `openid roles proxy`. CMA verifies
the credential, its scope and its current permissions.
The CMA same-origin browser session cookie is also supported.

1. Call `GET /auth/session` with the bearer credential. `authenticated: true` confirms
   identity. `api_commands: true` indicates eligibility for independent direct bearer commands.
   An omitted `api_commands` leaves eligibility unknown. Each operation still checks current
   permissions and the resource ACL.
2. Use `GET /api/v1/agents/{id}` to read an existing Agent you can access. To create an
   Agent, use `POST /api/v1/agents` and read its lifecycle operation with
   `GET /api/v1/agent-lifecycle/{id}` to obtain `agent_id`. The `workspace_id` or
   `sandbox_id` option reuses an existing environment subject to its ACL. Creating a
   new Sandbox also requires renewable owner delegation established through CMA sign-in.
3. Send a first message with `POST /api/v2/agents/{agent_id}/responses` using the same
   Agent ID in the path and in `conversation`, the message in `input`, and
   `stream: true`. Wait for that turn to settle before sending a follow-up. Use the
   same Agent for both turns and a fresh `Idempotency-Key` for each new turn.
   Retain the response and command IDs reported for accepted work.
4. If the stream disconnects, use `GET /api/v2/responses/{response_id}` or
   `GET /api/v2/commands/{command_id}` to read a known result. Use
   `GET /api/v2/responses/{response_id}/events` for read-only recovery, passing the last
   observed sequence as `starting_after`. These reads check current authorization.

If a write has an uncertain result, retry only the same operation with the original
credential in the original credential namespace, the exact payload, and the same
`Idempotency-Key`. The retry still requires current authorization. After a token refresh
or a grant change, do not automatically resend the uncertain write. Keep its result
unknown until you can verify it.

This focused contract covers Agent Manager operations. The full compatibility document
is available at `/openapi.json`."#;

fn prune_tags(document: &mut Value) {
    let used: BTreeSet<String> = document["paths"]
        .as_object()
        .into_iter()
        .flat_map(|paths| paths.values())
        .filter_map(Value::as_object)
        .flat_map(|item| {
            HTTP_METHODS
                .iter()
                .filter_map(move |method| item.get(*method))
        })
        .filter_map(|operation| operation["tags"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let existing = document["tags"].as_array().cloned().unwrap_or_default();
    document["tags"] = Value::Array(used.into_iter().map(|name| {
        existing.iter().find(|tag| tag["name"] == name).cloned().unwrap_or_else(|| {
            let description = match name.as_str() {
                "responses v2" => "Durable Agent messages, streaming responses and conversation history",
                "response controls v2" => "Observed-turn cancellation, steering, approvals, queued-input edits and immediate interruption with saved input",
                "agent events v2" => "Cursor-based Agent chronology snapshot and live events",
                _ => "Agent Manager operations",
            };
            json!({"name": name, "description": description})
        })
    }).collect());
}

type Component = (String, String);

fn reference_component(reference: &str) -> Option<Component> {
    let (kind, rest) = reference.strip_prefix("#/components/")?.split_once('/')?;
    let name = rest
        .split('/')
        .next()?
        .replace("~1", "/")
        .replace("~0", "~");
    Some((kind.to_owned(), name))
}

/// Collect schema references from a fragment.
#[doc(hidden)]
pub fn dependencies(value: &Value, found: &mut BTreeSet<Component>) {
    match value {
        Value::Array(values) => {
            for value in values {
                dependencies(value, found);
            }
        }
        Value::Object(object) => {
            if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
                found.extend(reference_component(reference));
            }
            // Discriminator mappings may use references or bare schema names.
            if let Some(mapping) = object
                .get("discriminator")
                .and_then(|value| value.get("mapping"))
                .and_then(Value::as_object)
            {
                for target in mapping.values().filter_map(Value::as_str) {
                    if let Some(component) = reference_component(target) {
                        found.insert(component);
                    } else if !target.contains(['/', ':', '#']) {
                        found.insert(("schemas".into(), target.into()));
                    }
                }
            }
            if let Some(requirements) = object.get("security").and_then(Value::as_array) {
                for requirement in requirements.iter().filter_map(Value::as_object) {
                    found.extend(
                        requirement
                            .keys()
                            .map(|name| ("securitySchemes".into(), name.clone())),
                    );
                }
            }
            for value in object.values() {
                dependencies(value, found);
            }
        }
        _ => {}
    }
}

/// Retain just the component schemas reached by the document.
#[doc(hidden)]
pub fn prune_components(document: &mut Value) {
    let components = document
        .as_object_mut()
        .expect("OpenAPI object")
        .remove("components")
        .unwrap_or_else(|| json!({}));
    let mut required = BTreeSet::new();
    dependencies(document, &mut required);
    let mut retained = BTreeSet::new();
    while let Some(component) = required
        .iter()
        .find(|key| !retained.contains(*key))
        .cloned()
    {
        let (kind, name) = &component;
        let value = components
            .get(kind)
            .and_then(|group| group.get(name))
            .expect("referenced OpenAPI component exists");
        dependencies(value, &mut required);
        retained.insert(component);
    }
    let mut result = Map::new();
    for (kind, name) in retained {
        result
            .entry(kind.clone())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("component group")
            .insert(name.clone(), components[&kind][&name].clone());
    }
    document["components"] = Value::Object(result);
}
