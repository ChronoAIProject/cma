#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Preserve the validation refusal or encode the same validated record.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        validate.requires((record,)),
        encode.requires((record,)),
    ensures validated_control_write_rule(record, validate, encode, result)
))]
pub fn validated_control_write<T, D, E>(
    record: &T,
    validate: impl FnOnce(&T) -> Result<(), E>,
    encode: impl FnOnce(&T) -> Result<D, E>,
) -> Result<D, E> {
    validate(record)?;
    encode(record)
}

/// Return the decoded record only after its validated indexed fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires decoded matches Ok(record) ==> compare.requires((&record,)),
    ensures indexed_control_read_rule(decoded, compare, mismatch, result)
))]
pub fn indexed_control_read<T, E>(
    decoded: Result<T, E>,
    compare: impl FnOnce(&T) -> Result<bool, E>,
    mismatch: E,
) -> Result<T, E> {
    let record = decoded?;
    if !compare(&record)? {
        return Err(mismatch);
    }
    Ok(record)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexValue<'a> {
    Text(&'a str),
    Signed(i64),
    Flag(bool),
    Unusable,
}

/// Compare the exact indexed copy, excluding the separately validated embedded record.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures control_index_agrees_rule(key, observed, expected, agrees)))]
pub fn control_index_agrees(key: &str, observed: IndexValue<'_>, expected: IndexValue<'_>) -> bool {
    if key == "record" {
        return true;
    }
    match (observed, expected) {
        (IndexValue::Text(left), IndexValue::Text(right)) => left == right,
        (IndexValue::Signed(left), IndexValue::Signed(right)) => left == right,
        (IndexValue::Flag(left), IndexValue::Flag(right)) => left == right,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlIndexKeys {
    Single(&'static str),
    Pair(&'static str, &'static str),
    Triple(&'static str, &'static str, &'static str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlLedgerIndex {
    pub name: &'static str,
    pub keys: ControlIndexKeys,
    pub direction: i32,
    pub unique: bool,
    pub partial: Option<(&'static str, bool)>,
}

/// Keep the five existing ordered indexes for observation, idempotency, discovery, history and pending custody.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures control_ledger_index_plan_rule(plan)))]
pub fn control_ledger_index_plan() -> [ControlLedgerIndex; 5] {
    [
        ControlLedgerIndex {
            name: "sandbox_control_observations",
            keys: ControlIndexKeys::Triple("queued", "record.admitted_at", "queue_deadline"),
            direction: 1,
            unique: false,
            partial: None,
        },
        ControlLedgerIndex {
            name: "sandbox_control_idempotency",
            keys: ControlIndexKeys::Pair("scope", "key_sha256"),
            direction: 1,
            unique: true,
            partial: None,
        },
        ControlLedgerIndex {
            name: "sandbox_control_discovery",
            keys: ControlIndexKeys::Pair("queued", "_id"),
            direction: 1,
            unique: false,
            partial: None,
        },
        ControlLedgerIndex {
            name: "sandbox_control_applied_history",
            keys: ControlIndexKeys::Pair("sandbox_id", "record.status.at"),
            direction: 1,
            unique: false,
            partial: Some(("queued", false)),
        },
        ControlLedgerIndex {
            name: "sandbox_control_pending",
            keys: ControlIndexKeys::Single("sandbox_id"),
            direction: 1,
            unique: true,
            partial: Some(("queued", true)),
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlRecordIndex<'a> {
    pub id: (&'static str, &'a str),
    pub schema: (&'static str, i64),
    pub sandbox: (&'static str, &'a str),
    pub scope: (&'static str, &'a str),
    pub key: (&'static str, &'a str),
    pub queued: (&'static str, bool),
    pub revision: (&'static str, i64),
    pub deadline: (&'static str, &'a str),
    pub record: &'static str,
}

/// Bind every index entry to its original value in the validated ledger record.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures control_record_index_plan_rule(command, schema, sandbox, scope, key, queued, revision, deadline, plan)))]
pub fn control_record_index_plan<'a>(
    command: &'a str,
    schema: i64,
    sandbox: &'a str,
    scope: &'a str,
    key: &'a str,
    queued: bool,
    revision: i64,
    deadline: &'a str,
) -> ControlRecordIndex<'a> {
    ControlRecordIndex {
        id: ("_id", command),
        schema: ("document_schema_version", schema),
        sandbox: ("sandbox_id", sandbox),
        scope: ("scope", scope),
        key: ("key_sha256", key),
        queued: ("queued", queued),
        revision: ("revision", revision),
        deadline: ("queue_deadline", deadline),
        record: "record",
    }
}
