//! Expand the two runtime switch validators in place. The V1 branch remains
//! valid throughout the expansion and the existing indexes still cover both versions.

use cma_runtime_policy::{versioned::AcceptanceRegistry, RuntimeSwitchKey, Scope};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use sha2::{Digest, Sha256};

use super::schema::{CHANGES, CHECKPOINTS, SETTINGS};
use crate::store::schema::index_contract_v1::{entries, missing};

pub(in crate::store) const COLLECTIONS: &[&str] = &[SETTINGS, CHANGES, CHECKPOINTS];
pub(in crate::store) const EXPANDED_COLLECTIONS: &[&str] = &[SETTINGS, CHANGES];

type Result<T> = std::result::Result<T, &'static str>;

fn object(fields: Document) -> Document {
    object_with_optional(fields, Document::new())
}

fn object_with_optional(mut required: Document, optional: Document) -> Document {
    let names: Vec<_> = required.keys().cloned().collect();
    required.extend(optional);
    doc! {
        "bsonType":"object",
        "required":names,
        "properties":required,
        "additionalProperties":false,
    }
}

fn acceptance_key() -> Document {
    let keys: Vec<_> = AcceptanceRegistry::keys(Scope::AgentManager)
        .map(|key| key.spec().name)
        .collect();
    doc! {"enum":keys}
}

fn validator_v2(collection: &str) -> Document {
    let string = doc! {"bsonType":"string"};
    let date = doc! {"bsonType":"date"};
    let digest = doc! {"bsonType":"string","pattern":"^[0-9a-f]{64}$"};
    let mut fields = doc! {
        "_id":&string, "epoch":&string,
        "revision":{"bsonType":"long","minimum":0},
        "document_schema_version":{"bsonType":"int","enum":[2_i32]},
        "registry_version":{"bsonType":"int","enum":[2_i32]},
        "environment":{"enum":["development","staging","production"]},
        "profile":{"enum":["acceptance-v2"]},"defaults_digest":&digest,
    };
    let count = AcceptanceRegistry::keys(Scope::AgentManager).count() as i32;
    let optional = match collection {
        SETTINGS => {
            let legacy = RuntimeSwitchKey::ALL
                .into_iter()
                .map(|key| (key.spec().name.to_owned(), doc! {"bsonType":"bool"}.into()))
                .collect::<Document>();
            let decision = object(doc! {
                "enabled":{"bsonType":["bool","null"]},
                "source":{"enum":["startup_explicit","startup_default","platform_override","environment_default","unavailable"]},
                "readiness":{"enum":["not_adopted","ready","blocked"]},
                "reason":{"enum":["startup","resolved","qualification_required","dependency_unavailable","projection_unavailable"]},
                "change_revision":{"bsonType":["string","null"],"pattern":"^(0|[1-9][0-9]{0,18})$"},
            });
            let entry = object(doc! {"key":acceptance_key(),"decision":decision});
            fields.extend(doc! {
                "_id":{"enum":["platform"]},"updated_at":&date,"last_change_id":&string,
                "legacy_overrides":{"bsonType":"object","properties":legacy,"additionalProperties":false},
                "decisions":{"bsonType":"array","minItems":count,"maxItems":count,"items":entry},
            });
            Document::new()
        }
        CHANGES => {
            let side = object(doc! {
                "override_value":{"bsonType":["bool","null"]},
                "effective":{"bsonType":"bool"},
            });
            let change = object(doc! {"key":acceptance_key(),"before":&side,"after":&side});
            fields.extend(doc! {
                "operation_id":&string,"actor":&string,"committed_at":&date,
                "reason_code":{"enum":["adopt","configure","restore_default","rollback"]},
                "request_digest":&digest,
                "changes":{"bsonType":"array","minItems":1,"maxItems":count,"items":change},
            });
            doc! {"issue_number":{"bsonType":"long","minimum":1}}
        }
        _ => unreachable!("only settings and changes admit V2 documents"),
    };
    doc! {"$jsonSchema":object_with_optional(fields, optional)}
}

fn validator_digest(validator: &Document) -> Result<String> {
    let bytes = serde_json_canonicalizer::to_vec(validator)
        .map_err(|_| "runtime switch validator could not be encoded")?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn v1_validator_digest(collection: &str) -> &'static str {
    // Fingerprints of the original validators in the frozen V1 schema source.
    // They allow an interrupted expansion to resume without accepting drift.
    match collection {
        SETTINGS => "8b2a66f8b738bc6c2598a042223b6c062a82f07a0c29ab5204a4c268ca01314d",
        CHANGES => "db72ce1da1198448fa1780f77f42e768a3f5b7ab8c1c5a92d1785657b4eb5281",
        CHECKPOINTS => "c576f96ed7a88e4841d2bdeceaee505aeae46e00514adbc32ed528dfcded5906",
        _ => unreachable!("collection is from the runtime switch schema"),
    }
}

fn expansion(collection: &str, current: &Document) -> Result<Option<Document>> {
    const DRIFT: &str = "runtime switch validator differs from the reviewed schema";
    let expected_v1 = v1_validator_digest(collection);
    let is_v1 = validator_digest(current)? == expected_v1;
    if collection == CHECKPOINTS {
        return if is_v1 { Ok(None) } else { Err(DRIFT) };
    }

    let v2 = validator_v2(collection);
    if is_v1 {
        return Ok(Some(doc! {"$or":[current.clone(),v2]}));
    }

    let [v1, expanded] = current.get_array("$or").map_err(|_| DRIFT)?.as_slice() else {
        return Err(DRIFT);
    };
    if current.len() != 1
        || validator_digest(v1.as_document().ok_or(DRIFT)?)? != expected_v1
        || expanded.as_document() != Some(&v2)
    {
        return Err(DRIFT);
    }
    Ok(None)
}

async fn inspect_collection(database: &Database, collection: &str) -> Result<Option<Document>> {
    let metadata = database
        .run_command(doc! {
            "listCollections":1,"filter":{"name":collection},
            "cursor":{"batchSize":2},"maxTimeMS":5000,
        })
        .await
        .map_err(|_| "runtime switch collection inventory unavailable")?;
    let specifications = entries(&metadata)?;
    let [specification] = specifications.as_slice() else {
        return Err("runtime switch V1 collection prerequisite unavailable");
    };
    let options = specification
        .get_document("options")
        .map_err(|_| "invalid collection options")?;
    if specification.get_str("name").ok() != Some(collection)
        || specification.get_str("type").ok() != Some("collection")
        || options.get_str("validationLevel").unwrap_or("strict") != "strict"
        || options.get_str("validationAction").unwrap_or("error") != "error"
        || options.keys().any(|key| {
            !matches!(
                key.as_str(),
                "validator" | "validationLevel" | "validationAction"
            )
        })
    {
        return Err("runtime switch collection options differ from the reviewed schema");
    }
    let current = options
        .get_document("validator")
        .map_err(|_| "missing runtime switch validator")?;
    let pending = expansion(collection, current)?;

    let indexes = database
        .run_command(doc! {
            "listIndexes":collection,"cursor":{"batchSize":16},"maxTimeMS":5000,
        })
        .await
        .map_err(|_| "runtime switch index inventory unavailable")?;
    let indexes = entries(&indexes)?;
    let primary = doc! {"name":"_id_","key":{"_id":1}};
    let revision =
        doc! {"name":"runtime_switch_revision_v1","key":{"epoch":1,"revision":1},"unique":true};
    if !missing(&indexes, &primary)?.is_empty()
        || (collection == CHANGES
            && (indexes.len() != 2 || !missing(&indexes, &revision)?.is_empty()))
        || (collection != CHANGES && indexes.len() != 1)
    {
        return Err("runtime switch indexes differ from the reviewed schema");
    }

    Ok(pending)
}

async fn plan(database: &Database) -> Result<Vec<(&'static str, Document)>> {
    let mut pending = Vec::new();
    for &collection in COLLECTIONS {
        if let Some(validator) = inspect_collection(database, collection).await? {
            pending.push((collection, validator));
        }
    }
    Ok(pending)
}

pub(in crate::store) async fn pending(database: &Database) -> Result<usize> {
    Ok(plan(database).await?.len())
}

pub(in crate::store) async fn apply_next(database: &Database) -> Result<bool> {
    let Some((collection, validator)) = plan(database).await?.into_iter().next() else {
        return Ok(false);
    };
    // The command is identical on every retry, including after an uncertain
    // acknowledgement or a lost lease.
    let result = database
        .run_command(doc! {
            "collMod":collection,"validator":validator,
            "validationLevel":"strict","validationAction":"error",
            "maxTimeMS":10000,"writeConcern":{"w":"majority","wtimeout":5000},
        })
        .await
        .map_err(|_| "runtime switch validator expansion outcome uncertain")?;
    if result.contains_key("writeConcernError") {
        return Err("runtime switch validator expansion acknowledgment uncertain");
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
