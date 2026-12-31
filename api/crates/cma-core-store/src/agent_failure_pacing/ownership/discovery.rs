//! Type-guard every partial BSON expression; Mongo $and does not short circuit.
use super::query_rules::{
    hold_numbers, hold_optional, hold_texts, lifecycle_name, parent_join, quiet_parent,
    EqualColumns,
};
use super::*;
use crate::core_store::SANDBOXES;

const MAX_BYTES: i64 = 4096;
const PARENT: &str = "$_ownership_retry_parent";

// formal: blocked — Build a type test for one stored path. | MongoDB aggregation | The server evaluates the fixed expression on the stored value. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
fn is_type(path: &str, types: &[&str]) -> Document {
    doc! {"$in": [{"$type": path}, types]}
}
// formal: blocked — Read a stored text or the empty text. | MongoDB aggregation | The server evaluates the fixed expression on the stored value. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
fn string(path: &str) -> Document {
    doc! {"$cond": [is_type(path, &["string"]), path, ""]}
}
// formal: blocked — Build the 1 to 512 byte test for one stored text. | MongoDB aggregation | The server evaluates the fixed expression on the stored value. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
fn bounded_string(path: &str) -> Document {
    doc! {"$and": [is_type(path, &["string"]),
    {"$gt": [{"$strLenBytes": string(path)}, 0]},
    {"$lte": [{"$strLenBytes": string(path)}, 512]}]}
}
// formal: blocked — Build the integer type and range test for one stored path. | MongoDB aggregation | The server evaluates the fixed expression on the stored value. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
fn number(path: &str, min: i64, max: i64) -> Document {
    doc! {"$and": [is_type(path, &["int", "long"]), {"$gte": [path, min]}, {"$lte": [path, max]}]}
}
// formal: blocked — Read a stored object or the empty object. | MongoDB aggregation | The server evaluates the fixed expression on the stored value. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
fn object(path: &str) -> Document {
    doc! {"$cond": [is_type(path, &["object"]), path, {}]}
}
// formal: blocked — Read a missing value as null. | MongoDB aggregation | The server evaluates the fixed expression on the stored value. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
fn normalized(path: &str) -> Document {
    doc! {"$ifNull": [path, Bson::Null]}
}

// formal: blocked — Build the version and protocol relation of the retained work reader. | MongoDB aggregation | The server evaluates the fixed expression on the joined parent. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
fn parent_schema() -> Document {
    use crate::work_schema::{
        MANAGED_MACHINE_ORIGIN_VERSION, PREPARED_VERSION, RENEWED_VERSION,
        RUNTIME_IMAGE_ORIGIN_VERSION,
    };
    let schema = "$_ownership_retry_parent.document_schema_version";
    let work = "$_ownership_retry_parent.record.work";
    let protocol = format!("{work}.authority_protocol");
    let proof = format!("{work}.prepared_installation_digest");
    let absent_proof = is_type(&proof, &["missing"]);
    let prepared_proof = doc! {"$or": [is_type(&proof, &["null"]), {"$regexMatch": {
    "input": string(&proof), "regex": "^[0-9a-f]{64}$"}}]};
    let lifecycle = "$_ownership_retry_parent.record.lifecycle";
    let origin = format!("{lifecycle}.runtime_image_origin");
    // Match the retained work reader's version/protocol relation without
    // pulling the complete parent aggregate into every discovery lookup.
    doc! {"$and": [
        is_type(schema, &["int", "long"]), is_type(work, &["object"]),
        {"$or": [is_type(&protocol, &["missing"]), {"$eq": [&protocol, "renewed_v1"]}]},
        {"$or": [
            {"$and": [
                {"$or": [
                    {"$and": [{"$eq": [schema, RUNTIME_IMAGE_ORIGIN_VERSION]},
                        {"$in": [{"$ifNull": [&origin, Bson::Null]}, ["managed_desktop", "user_selected"]]}]},
                    {"$and": [{"$eq": [schema, MANAGED_MACHINE_ORIGIN_VERSION]},
                        {"$eq": [&origin, "managed_machine"]}]},
                ]},
                {"$or": [absent_proof.clone(), prepared_proof.clone()]},
                is_type(&format!("{lifecycle}.custom_runtime"), &["missing"]),
                is_type(&format!("{lifecycle}.runtime_migration_admission"), &["missing"])]},
            {"$and": [{"$eq": [schema, 1]}, is_type(&protocol, &["missing"]), absent_proof.clone()]},
            {"$and": [{"$eq": [schema, RENEWED_VERSION]}, {"$eq": [&protocol, "renewed_v1"]}, absent_proof.clone()]},
            {"$and": [{"$eq": [schema, PREPARED_VERSION]}, {"$not": [absent_proof]}, prepared_proof]},
        ]},
    ]}
}

// formal: blocked — Build the stored hint check with the same bounds as the reader. | MongoDB aggregation | The server evaluates the fixed expression on the stored hint. | ownership_hold::an_enabled_hint_is_checked_with_the_reader_bounds
pub fn active(now: &Bson) -> Document {
    let h = format!("${FIELD}");
    let mut valid = vec![
        doc! {"$eq": [{"$size": {"$objectToArray": object(&h)}}, 11]},
        doc! {"$lte": [{"$bsonSize": object(&h)}, MAX_BYTES]},
        doc! {"$eq": [{"$size": {"$objectToArray": object(&format!("{h}.key"))}}, 15]},
        doc! {"$eq": [format!("{h}.version"), 1]},
        doc! {"$eq": [format!("{h}.retry_classifier_version"), 1]},
        doc! {"$eq": [format!("{h}.owner_protocol"), i64::from(OWNER_PROTOCOL_VERSION)]},
        doc! {"$eq": [format!("{h}.receiver_lease_ms"), RECEIVER_LEASE_MS as i64]},
        doc! {"$in": [format!("{h}.reason"), ["capability_missing", "challenge_protocol_mismatch", "challenge_lifetime_mismatch"]]},
        doc! {"$regexMatch": {"input": string(&format!("{h}.observation")),
        "regex": "^([0-9a-f]{64}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$"}},
        number(&format!("{h}.owner_epoch"), 1, i64::MAX),
        number(&format!("{h}.claimed_revision"), 1, i64::MAX),
    ];
    for field in [
        "version",
        "retry_classifier_version",
        "owner_protocol",
        "receiver_lease_ms",
    ] {
        valid.push(is_type(&format!("{h}.{field}"), &["int", "long"]));
    }
    for column in hold_texts() {
        valid.push(bounded_string(&format!("{h}.key.{}", column.key)));
    }
    for column in hold_numbers() {
        valid.push(number(
            &format!("{h}.key.{}", column.key),
            column.from,
            column.to,
        ));
    }
    let boot = format!("{h}.key.boot_id");
    let provision = format!("{h}.key.provision_generation");
    valid.push(doc! {"$or": [is_type(&boot, &["null"]), bounded_string(&boot)]});
    valid.push(doc! {"$or": [is_type(&provision, &["null"]), number(&provision, 1, i64::MAX)]});
    let observed = format!("{h}.observed_at");
    let until = format!("{h}.until");
    // Both operands are dates before subtraction is evaluated, even for scalar
    // or future-version hints supplied by an older or malformed writer.
    valid.push(doc! {"$cond": [
        {"$and": [is_type(&observed, &["date"]), is_type(&until, &["date"])]},
        {"$and": [{"$eq": [{"$subtract": [&until, &observed]}, HOLD_MS]},
            {"$lte": [&observed, now]}, {"$gt": [&until, now]}]}, false,
    ]});
    doc! {"$and": valid}
}

// formal: core — Drop the held Agents only when hints are enabled, with the same key comparison as the reader. | MongoDB aggregation | Render the join, the quiet parent and each compared column; the server joins the exact parent and removes the rows whose hint holds. | agent_failure_pacing::ownership::query_rules::hold_numbers
pub fn filter(enabled: bool, now: &Bson) -> Vec<Document> {
    if !enabled {
        return vec![];
    }
    // `active(now)` gates the `$lookup` sub-pipeline via `$$active`. When it
    // is false, `_ownership_retry_parents` is empty, `_ownership_retry_parent`
    // is missing, and the parent checks below evaluate to false without
    // duplicating the hint validation AST.
    let mut equal = joined_parent();
    let h = format!("${FIELD}.key");
    for column in hold_texts() {
        equal.push(doc! {"$eq": [format!("{h}.{}", column.key), column.stored]});
    }
    for column in hold_numbers() {
        let missing = is_type(column.stored, &["missing"]);
        let mut present = number(column.stored, column.from, column.to);
        if column.long_only {
            present = doc! {"$and": [is_type(column.stored, &["long"]), present]};
        }
        let mut current = Bson::String(column.stored.into());
        if column.missing_is_zero {
            present = doc! {"$or": [missing.clone(), present]};
            current = Bson::Document(doc! {"$cond": [missing, 0_i64, column.stored]});
        }
        equal.push(present);
        equal.push(doc! {"$eq": [format!("{h}.{}", column.key), current]});
    }
    let optional = hold_optional();
    for field in [optional.boot, optional.provision] {
        let stored = format!("{PARENT}.record.runtime.{field}");
        let current = if optional.missing_is_null {
            Bson::Document(normalized(&stored))
        } else {
            Bson::String(stored)
        };
        equal.push(doc! {"$eq": [format!("{h}.{field}"), current]});
    }
    let provision = format!("{PARENT}.record.runtime.{}", optional.provision);
    equal.push(
        doc! {"$or": [is_type(&provision, &["null", "missing"]), number(&provision, optional.provision_from, i64::MAX)]},
    );
    vec![
        doc! {"$lookup": {"from": SANDBOXES,
        "localField": "record.sandbox_id", "foreignField": "_id",
        "let": {"id": "$record.sandbox_id", "active": active(now)},
        "pipeline": [{"$match": {"$expr": {"$and": ["$$active", {"$eq": ["$_id", "$$id"]}]}}},
            {"$project": {"_id": 1, "owner": 1, "revision": 1, "document_schema_version": 1,
                "record.id": 1, "record.owner": 1, "record.revision": 1, "record.status": 1,
                "record.work.authority_protocol": 1, "record.work.prepared_installation_digest": 1,
                "record.runtime": 1, "record.lifecycle.checkpoint_capture": 1,
                    "record.lifecycle.runtime_update": 1, "record.lifecycle.runtime_provision": 1,
                    "record.lifecycle.suspended_runtime": 1, "record.lifecycle.home_recovery": 1,
                    "record.lifecycle.unpublished_recovery": 1, "record.lifecycle.retirement_archive": 1,
                    "record.lifecycle.runtime_generation_high_water": 1,
                    "record.lifecycle.runtime_image_origin": 1, "record.lifecycle.custom_runtime": 1,
                    "record.lifecycle.runtime_migration_admission": 1}}],
        "as": "_ownership_retry_parents"}},
        doc! {"$set": {"_ownership_retry_parent": {"$arrayElemAt": ["$_ownership_retry_parents", 0]}}},
        doc! {"$match": {"$expr": {"$not": [{"$and": equal}]}}},
        doc! {"$unset": ["_ownership_retry_parents", "_ownership_retry_parent"]},
    ]
}

// formal: core — Match the exact, quiet parent of an Agent that may reattach. | MongoDB aggregation | Add the fixed reattachment and version conditions to each pair of equal columns, the status and each absent column. | agent_failure_pacing::ownership::query_rules::quiet_parent
fn joined_parent() -> Vec<Document> {
    let join = parent_join();
    let parent = quiet_parent();
    let same = |pair: &EqualColumns| doc! {"$eq": [pair.parent, pair.other]};
    let absent = |path: &str| doc! {"$eq": [normalized(path), Bson::Null]};
    let mut equal = vec![
        super::super::discovery::retained_connection(),
        doc! {"$eq": [format!("{PARENT}.record.status"), parent.status.name()]},
        same(&join.record_id),
        same(&join.record_owner),
        same(&join.row_id),
        same(&join.row_owner),
        same(&join.revisions),
        is_type(join.revisions.parent, &["long"]),
        number(join.revisions.parent, join.revision_from, i64::MAX),
        number(join.revisions.other, join.revision_from, i64::MAX),
        parent_schema(),
    ];
    equal.extend(
        join.agent_absent
            .map(|field| absent(&format!("$record.{field}"))),
    );
    let lifecycle = format!("{PARENT}.record.lifecycle");
    for work in parent.absent {
        equal.push(absent(&format!("{lifecycle}.{}", lifecycle_name(work))));
    }
    if parent.archive_settled {
        equal.push(doc! {"$or": [
            absent(&format!("{lifecycle}.retirement_archive")),
            {"$ne": [normalized(&format!("{lifecycle}.retirement_archive.verified")), Bson::Null]},
        ]});
    }
    equal
}
