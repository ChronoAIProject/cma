use serde_json::{json, Map, Value};

fn object(properties: Value) -> Value {
    let required = properties
        .as_object()
        .expect("static properties")
        .keys()
        .collect::<Vec<_>>();
    json!({"type":"object","required":required,"additionalProperties":false,"properties":properties})
}

fn reference(name: &str) -> Value {
    json!({"$ref":format!("#/components/schemas/{name}")})
}

fn nullable(schema: Value) -> Value {
    json!({"anyOf":[schema,{"type":"null"}]})
}

pub(super) fn extend(paths: &mut Map<String, Value>, schemas: &mut Value) {
    let count = json!({"type":"integer","minimum":0});
    let time = json!({"type":"integer","minimum":0,"maximum":8640000000000000_u64});
    let revision = json!({"type":"integer","minimum":1,"maximum":128});
    let identity = json!({"type":"string","pattern":"^[a-f0-9]{64}$"});
    schemas["UsageReceiptReference"] =
        object(json!({"evidence_id":identity,"evidence_sha256":identity}));
    schemas["UsageReceiptQuantity"] = object(json!({
        "numerator":{"type":"string","pattern":"^(0|[1-9][0-9]{0,399})$"},
        "denominator":{"type":"string","pattern":"^[1-9][0-9]{0,399}$"}
    }));
    let exact = nullable(reference("UsageReceiptQuantity"));
    schemas["UsageReceiptInterval"] = object(json!({
        "from_ms":time,"to_ms":time,"expected_ms":count,
        "measurement_status":{"type":"string","enum":["measured","estimated","pending","unmapped","not_running","not_allocated"]},
        "measured_quantity":exact,"estimated_quantity":exact,"allocation_cap":exact,
        "derivation":{"type":["string","null"],"enum":["counter_delta","proportional_counter_delta","left_hold","neighboring_rates",null]},
        "reason":{"type":["string","null"],"enum":["missing_allocation","no_observation","no_usable_pvc_sample","attribution_unresolved","counter_reset","precision","sampling_gap","multiple_physical_series",null]}
    }));
    let coverage = object(json!({
        "expected_ms":count,"measured_ms":count,"estimated_ms":count,"pending_ms":count,
        "unmapped_ms":count,"not_running_ms":count,"not_allocated_ms":count
    }));
    schemas["UsageReceiptMetric"] = object(json!({
        "metric_code":{"type":"string"},"unit":{"type":"string","enum":["core_seconds","byte_milliseconds"]},
        "coverage":coverage,
        "measured_quantity":exact,"estimated_quantity":exact,"known_subtotal":exact,"complete_quantity":exact,
        "intervals":{"type":"array","items":reference("UsageReceiptInterval")}
    }));
    schemas["UsageReceipt"] = object(json!({
        "source_kind":{"type":"string","const":"measured_evidence"},
        "coverage_basis":{"type":"string","const":"wall_time_ms"},
        "sandbox_id":{"type":"string"},"owner_id":{"type":"string"},
        "from_ms":time,"to_ms":time,"source_cutoff_ms":time,
        "evidence_id":identity,"evidence_sha256":identity,"revision":revision,
        "correction_of":nullable(reference("UsageReceiptReference")),
        "metric_definition_version":{"type":"integer","const":1},
        "metrics":{"type":"array","minItems":3,"maxItems":3,"items":reference("UsageReceiptMetric")}
    }));
    schemas["UsageReceiptView"] = object(json!({
        "schema_version":{"type":"integer","const":1},
        "receipt":nullable(reference("UsageReceipt"))
    }));
    let retry_after = json!({
        "Retry-After": { "description": "Retry after 2 seconds", "schema": { "type": "integer", "minimum": 0 } }
    });
    let problem = json!({"application/problem+json":{"schema":reference("ProblemDocument")}});
    for (prefix, principal) in [("/api/v1/usage", "owner"), ("/api/v1/admin/usage", "admin")] {
        paths.insert(format!("{prefix}/metrics/receipts/sandboxes/{{sandbox}}"), json!({"get":{
            "operationId":format!("{principal}UsageReceipt"),
            "tags":["usage-metrics"],
            "summary":"Read frozen usage evidence for one Sandbox and period",
            "description":"The selected instant belongs to a UTC half-open period. Omit revision for the most recent retained revision of that period. Amounts are exact usage quantities. Provider settlement is unavailable in this view.",
            "parameters":[
                {"name":"sandbox","in":"path","required":true,"schema":{"type":"string","pattern":"^sbx_[a-f0-9]{32}$"}},
                {"name":"at_ms","in":"query","required":true,"schema":time},
                {"name":"revision","in":"query","required":false,"schema":revision}
            ],
            "responses":{
                "200":{"description":"Authorized evidence or an empty receipt; private, no-store","content":{"application/json":{"schema":reference("UsageReceiptView")}}},
                "400":{"description":"Invalid Sandbox, timestamp or revision"},
                "401":{"description":"Authentication required"},
                "403":{"description":"Reporting capability required"},
                "404":{"description":"Sandbox usage inaccessible"},
                "429":{"description":"reporting_budget_exceeded. The reporting budget is exhausted.","headers":retry_after,"content":problem},
                "501":{"description":"Usage receipts are disabled"},
                "503":{"description":"Usage evidence temporarily unavailable","headers":retry_after,"content":problem}
            }
        }}));
    }
}
