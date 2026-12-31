use super::*;

// formal: core — Select the fixed validator of one collection. | BSON | Render its original fields, bounds and alternatives. | agent_log_segments::schema::rules::schema_extras
pub(super) fn validator(name: &str) -> Document {
    let collection = schema_collection(name);
    let extras = schema_extras(collection);
    let mut properties =
        doc! {"_id":{"bsonType":"string"},"format_version":{"bsonType":"long","enum":[1_i64]}};
    let (strings, numbers, binaries): (&[&str], &[&str], &[&str]) = match collection {
        SchemaCollection::Recovery => return super::recovery::validator(),
        SchemaCollection::Gates => return controls::gate(),
        SchemaCollection::Admissions => return controls::admission(),
        SchemaCollection::Heads => (
            &[
                "incarnation",
                "migration_id",
                "required_reader",
                "evidence_generation",
            ],
            &[
                "revision",
                "active_ordinal",
                "active_start_seq",
                "last_seq",
                "active_count",
                "active_bytes",
                "lifetime_count",
                "lifetime_bytes",
                "projection_format",
                "projection_through",
            ],
            &[],
        ),
        SchemaCollection::Segments => (
            &[
                "agent_id",
                "incarnation",
                "digest_version",
                "sealing_operation",
                "source_format",
                "storage_kind",
            ],
            &[
                "ordinal",
                "start_seq",
                "end_seq",
                "entry_count",
                "encoded_bytes",
                "prefix_count",
                "prefix_bytes",
            ],
            &["leaf_digests", "seal_digest"],
        ),
        SchemaCollection::Publications => (
            &["agent_id", "incarnation", "publication_key", "appended_at"],
            &[
                "expected_revision",
                "expected_seq",
                "first_seq",
                "last_seq",
                "result_revision",
                "head_revision",
                "active_ordinal",
            ],
            &["fingerprint", "result_digest"],
        ),
        SchemaCollection::Projections => (
            &["incarnation", "evidence_generation"],
            &["through_seq", "head_revision"],
            &[],
        ),
        SchemaCollection::Evidence => (
            &[
                "agent_id",
                "incarnation",
                "kind",
                "entity_key",
                "evidence_generation",
            ],
            &["through_seq", "head_revision"],
            &[],
        ),
        SchemaCollection::Audits => (
            &[
                "agent_id",
                "incarnation",
                "audit_id",
                "holder",
                "status",
                "result_generation",
            ],
            &[
                "fence",
                "expires_at_ms",
                "through_seq",
                "head_revision",
                "step",
            ],
            &[],
        ),
        SchemaCollection::Unlisted => unreachable!("fixed segment collection inventory"),
    };
    for field in strings {
        properties.insert(*field, doc! {"bsonType":"string"});
    }
    for field in numbers {
        properties.insert(*field, doc! {"bsonType":"long","minimum":0_i64});
    }
    for field in binaries {
        properties.insert(*field, doc! {"bsonType":"binData"});
    }
    if extras.previous_seal {
        properties.insert("previous_seal", doc! {"bsonType":["null","binData"]});
    }
    if extras.record {
        properties.insert("record", doc! {"bsonType":"object"});
    }
    if extras.captured_source {
        properties.insert("captured_head", doc! {"bsonType":"object"});
        properties.insert("captured_agent", doc! {"bsonType":"object"});
        properties.insert("format_version", doc! {"bsonType":"long","enum":[2_i64]});
        properties.insert("completed", doc! {"bsonType":"object"});
        properties.insert("stage", doc! {"bsonType":["null","object"]});
    }
    let required: Vec<_> = properties.keys().cloned().collect();
    if extras.agent_digest {
        properties.insert(
            "format_version",
            doc! {"bsonType":"long","enum":[1_i64,2_i64]},
        );
        properties.insert("agent_digest", doc! {"bsonType":"binData"});
    }
    if extras.output_change {
        properties.insert(
            "turn_sequence",
            doc! {"bsonType":"long","minimum":1_i64,"maximum":super::super::MAX_SEQUENCE},
        );
        properties.insert(
            "change_ordinal",
            doc! {"bsonType":"long","minimum":0_i64,"maximum":super::super::MAX_SEQUENCE},
        );
    }
    let mut result = doc! {"$jsonSchema":{"bsonType":"object","required":required,"additionalProperties":false,"properties":properties}};
    if extras.agent_digest {
        result.insert(
            "$or",
            vec![
                doc! {"format_version":1_i64,"agent_digest":{"$exists":false}},
                doc! {"format_version":2_i64,"agent_digest":{"$exists":true}},
            ],
        );
    }
    if extras.output_change {
        result.insert(
            "$or",
            vec![
                doc! {"kind":{"$ne":"output_change"},
                "turn_sequence":{"$exists":false},"change_ordinal":{"$exists":false}},
                doc! {"kind":"output_change","turn_sequence":{"$exists":true},
                "change_ordinal":{"$exists":true},"record.type":"output_change",
                "record.change.turn_sequence":{"$type":"long"},
                "record.change.ordinal":{"$type":"long"},
                "$expr":{"$and":[
                    {"$eq":["$turn_sequence","$record.change.turn_sequence"]},
                    {"$eq":["$change_ordinal","$record.change.ordinal"]}
                ]}},
            ],
        );
    }
    result
}
