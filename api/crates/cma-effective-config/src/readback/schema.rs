//! Shared JSON Schema for the additive readback projection.
use cma_runtime_policy::{RegistryV1, Scope};
use serde_json::{json, Value};

fn object(properties: Value) -> Value {
    let mut required: Vec<_> = properties
        .as_object()
        .expect("schema properties")
        .keys()
        .collect();
    // Features unified by other workspace crates can change JSON map iteration order.
    required.sort_unstable();
    json!({"type": "object", "properties": properties, "required": required,
        "additionalProperties": false})
}

fn enumeration(values: &[&str]) -> Value {
    json!({"type": "string", "enum": values})
}

fn array(items: Value) -> Value {
    json!({"type": "array", "items": items})
}

fn nullable(schema: Value) -> Value {
    json!({"oneOf": [schema, {"type": "null"}]})
}

pub fn readback_schema(scope: Scope) -> Value {
    let digest = json!({"type": "string", "pattern": "^sha256:[a-f0-9]{64}$"});
    let uuid = json!({"type": "string", "format": "uuid",
        "pattern": "^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$"});
    let instant = json!({"type": "string", "format": "date-time"});
    let age = json!({"type": "integer", "minimum": 0});
    let source = enumeration(&["environment", "platform"]);
    let keys: Vec<_> = RegistryV1::keys(scope)
        .filter(|key| key.spec().owner == scope)
        .map(|key| key.spec().name)
        .collect();
    let key = enumeration(&keys);
    let code = enumeration(&[
        "unregistered",
        "invalid_descriptor",
        "missing_observation",
        "unresolved_read",
        "conflicting_observation",
        "projection_refused",
        "invalid_state",
    ]);
    let coverage_error = json!({
        "type": "object", "properties": {"name": {"type": "string"}, "code": code},
        "required": ["code"], "additionalProperties": false
    });
    let version = object(json!({
        "epoch": uuid,
        "revision": {"type": "string", "pattern": "^(0|[1-9][0-9]{0,18})$"},
        "document_schema_version": {"type": "integer", "minimum": 1, "maximum": 1},
        "registry_version": {"type": "integer", "minimum": 1},
        "defaults_hash": {"type": "string", "pattern": "^[a-f0-9]{64}$"}
    }));
    object(json!({
        "catalog_version": {"type": "integer", "minimum": 1, "maximum": 65535},
        "catalog_digest": digest,
        "process_instance": uuid,
        "startup_snapshot_id": uuid,
        "observed_at": instant,
        "process_uptime_ms": age,
        "deployment": object(json!({
            "generation": {"type": "null"},
            "binding": enumeration(&["unknown"])
        })),
        "startup": object(json!({
            "digest": digest,
            "captured_at": instant,
            "coverage": object(json!({
                "unresolved_public": array(json!({"type": "string"})),
                "errors": array(coverage_error)
            }))
        })),
        "runtime": object(json!({
            "source": source,
            "version": nullable(version),
            "freshness": enumeration(&["environment", "fresh", "stale", "cold_fallback"]),
            "source_age_ms": nullable(age),
            "observed_at": instant,
            "effective_digest": digest,
            "values": array(object(json!({
                "key": key, "value": {"type": "boolean"}, "source": source,
                "decision": enumeration(&["allowed", "denied", "not_applicable"])
            })))
        })),
        "coverage": object(json!({
            "complete_for_keys": array(key.clone()),
            "unknown_keys": array(key),
            "reason_codes": array(enumeration(&["runtime_keys_only", "startup_coverage_incomplete",
                "runtime_key_unavailable"]))
        }))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_fields_have_stable_order() {
        fn check(node: &Value) {
            match node {
                Value::Object(properties) => {
                    if let Some(fields) = properties.get("required") {
                        let fields = fields.as_array().unwrap();
                        let names: Vec<_> =
                            fields.iter().map(|field| field.as_str().unwrap()).collect();
                        assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
                    }
                    for child in properties.values() {
                        check(child);
                    }
                }
                Value::Array(items) => {
                    for child in items {
                        check(child);
                    }
                }
                _ => {}
            }
        }

        for scope in [Scope::AgentManager, Scope::EventGateway] {
            check(&readback_schema(scope));
        }
    }
}
