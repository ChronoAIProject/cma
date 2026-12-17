//! Additive schema for settings, immutable receipts, and Activity progress.

use mongodb::{
    bson::{doc, Document},
    Database,
};

use crate::store::schema::index_contract_v1::{entries, missing};

pub(in crate::store) const SETTINGS: &str = "platform_runtime_switches";
pub(in crate::store) const CHANGES: &str = "platform_runtime_switch_changes";
pub(in crate::store) const CHECKPOINTS: &str = "platform_runtime_switch_activity_progress";
pub(in crate::store) const COLLECTIONS: &[&str] = &[SETTINGS, CHANGES, CHECKPOINTS];

enum Ddl {
    Collection(&'static str, Document),
    Index(&'static str, Document),
}

fn validator(name: &str) -> Document {
    use cma_runtime_policy::RuntimeSwitchKey;

    let string = doc! {"bsonType":"string"};
    let date = doc! {"bsonType":"date"};
    let revision = doc! {"bsonType":"long", "minimum":0};
    let mut fields = doc! {"_id": &string, "revision": &revision};
    if name != CHECKPOINTS {
        fields.extend(doc! {
            "epoch": &string,
            "document_schema_version":{"bsonType":"int","enum":[1_i32]},
            "registry_version":{"bsonType":"int","enum":[1_i32]},
            "defaults_hash":{"bsonType":"string","pattern":"^[0-9a-f]{64}$"},
        });
    }
    match name {
        SETTINGS => {
            let switches = RuntimeSwitchKey::ALL
                .into_iter()
                .chain([RuntimeSwitchKey::RetiredContextRetry])
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|key| (key.spec().name.to_owned(), doc! {"bsonType":"bool"}.into()))
                .collect::<Document>();
            fields.extend(doc! {
                "_id": {"enum":["platform"]},
                "updated_at": &date,
                "last_change_id": &string,
                "overrides":{"bsonType":"object","properties":switches,"additionalProperties":false},
            });
        }
        CHANGES => {
            fields.extend(doc! {
                "operation_id": &string, "actor": &string, "committed_at": &date,
                "reason_code":{"enum":["configure","restore_default","rollback","initialize"]},
                "request_digest":{"bsonType":"string","pattern":"^[0-9a-f]{64}$"},
                "diff":{"bsonType":"array","minItems":1,"maxItems":13},
            });
        }
        CHECKPOINTS => {}
        _ => unreachable!("collection is from the schema registry"),
    }
    let required: Vec<_> = fields.keys().cloned().collect();
    if name == CHANGES {
        fields.insert("issue_number", doc! {"bsonType":"long","minimum":1});
    }
    doc! {"$jsonSchema":{
        "bsonType":"object", "required":required, "properties":fields, "additionalProperties":false,
    }}
}

fn revision_index() -> Document {
    doc! {"name":"runtime_switch_revision_v1","key":{"epoch":1,"revision":1},"unique":true}
}

async fn plan(database: &Database) -> Result<Vec<Ddl>, &'static str> {
    let mut pending = Vec::new();
    for &name in COLLECTIONS {
        let expected = validator(name);
        let specifications = database.run_command(doc! {
            "listCollections":1,"filter":{"name":name},"cursor":{"batchSize":2},"maxTimeMS":5000,
        }).await.map_err(|_| "runtime switch collection inventory unavailable")?;
        let specifications = entries(&specifications)?;
        let Some(specification) = specifications.first() else {
            pending.push(Ddl::Collection(name, expected));
            if name == CHANGES {
                pending.push(Ddl::Index(name, revision_index()));
            }
            continue;
        };
        let options = specification
            .get_document("options")
            .map_err(|_| "invalid collection options")?;
        if specifications.len() != 1
            || specification.get_str("name").ok() != Some(name)
            || specification.get_str("type").ok() != Some("collection")
            || options.get_document("validator").ok() != Some(&expected)
            || options.get_str("validationLevel").unwrap_or("strict") != "strict"
            || options.get_str("validationAction").unwrap_or("error") != "error"
            || options.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "validator" | "validationLevel" | "validationAction"
                )
            })
        {
            return Err("runtime switch collection differs from the reviewed schema");
        }
        let indexes = database
            .run_command(doc! {
                "listIndexes":name,"cursor":{"batchSize":16},"maxTimeMS":5000,
            })
            .await
            .map_err(|_| "runtime switch index inventory unavailable")?;
        let indexes = entries(&indexes)?;
        if !missing(&indexes, &doc! {"name":"_id_","key":{"_id":1}})?.is_empty()
            || indexes
                .iter()
                .any(|index| match index.get_str("name").ok() {
                    Some("_id_") => false,
                    Some("runtime_switch_revision_v1") => name != CHANGES,
                    _ => true,
                })
        {
            return Err("runtime switch indexes differ from the reviewed schema");
        }
        if name == CHANGES {
            pending.extend(
                missing(&indexes, &revision_index())?
                    .into_iter()
                    .map(|index| Ddl::Index(name, index)),
            );
        }
    }
    Ok(pending)
}

pub(in crate::store) async fn pending(database: &Database) -> Result<usize, &'static str> {
    Ok(plan(database).await?.len())
}

pub(in crate::store) async fn apply_next(database: &Database) -> Result<bool, &'static str> {
    let Some(effect) = plan(database).await?.into_iter().next() else {
        return Ok(false);
    };
    let mut command = match effect {
        Ddl::Collection(name, validator) => doc! {
            "create":name, "validator":validator, "validationLevel":"strict","validationAction":"error",
        },
        Ddl::Index(name, index) => doc! {"createIndexes":name,"indexes":[index]},
    };
    command.insert("maxTimeMS", 10_000);
    command.insert("writeConcern", doc! {"w":"majority","wtimeout":5000});
    let reply = database
        .run_command(command)
        .await
        .map_err(|_| "runtime switch DDL outcome uncertain")?;
    if reply.contains_key("writeConcernError") {
        return Err("runtime switch DDL acknowledgment uncertain");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    #[test]
    fn retained_switch_overrides_keep_the_existing_storage_schema() {
        let schema = super::validator(super::SETTINGS);
        let overrides = schema
            .get_document("$jsonSchema")
            .unwrap()
            .get_document("properties")
            .unwrap()
            .get_document("overrides")
            .unwrap();
        let keys = overrides.get_document("properties").unwrap();
        assert_eq!(keys.len(), 13);
        assert!(keys.contains_key(
            cma_runtime_policy::RuntimeSwitchKey::RetiredContextRetry
                .spec()
                .name
        ));
        assert!(!overrides.get_bool("additionalProperties").unwrap());
    }
}
