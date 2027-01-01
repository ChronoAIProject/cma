//! Check frozen format-2 BSON before Serde can normalize omitted/null/numbers.
use super::invalid;
use cma_core_store::{
    agent_capacity_recovery::{
        carrier_discriminators::{
            recovery_open_step_matches, recovery_result_digest_size_matches,
            recovery_work_phase_matches, recovery_work_version_matches,
        },
        carrier_envelope::recovery_carrier_format_matches,
        carrier_fields::recovery_carrier_fields_match,
        carrier_key::recovery_carrier_key_matches,
        carrier_nullable::{recovery_carrier_nullable, recovery_carrier_omittable, NullableField},
        carrier_scalars::{recovery_carrier_long_fits, recovery_carrier_text_fits},
    },
    rules::lower_hex_64,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Bson, Document};

type Checked<T = ()> = Result<T, SandboxStoreError>;
const SEQUENCE: i64 = 9_007_199_254_740_991;

pub(super) fn validate(row: &Document) -> Checked {
    fields(
        row,
        &["_id", "format_version", "agent_id", "work", "result"],
        &[],
    )?;
    if !recovery_carrier_format_matches(row.get_i64("format_version").ok()) {
        return Err(invalid());
    }
    let key = text(row, "_id", 82, 82)?;
    if !recovery_carrier_key_matches(key.as_bytes()) {
        return Err(invalid());
    }
    text(row, "agent_id", 1, 512)?;
    let work = object(row, "work")?;
    fields(
        work,
        &[
            "format_version",
            "request",
            "target",
            "phase",
            "revision",
            "attempts",
            "next_fence",
            "lease",
            "ready_at",
            "completed_at",
        ],
        &[],
    )?;
    if !recovery_work_version_matches(work.get_i32("format_version").ok()) {
        return Err(invalid());
    }
    request(object(work, "request")?)?;
    target(object(work, "target")?)?;
    if !recovery_work_phase_matches(text(work, "phase", 1, 16)?) {
        return Err(invalid());
    }
    long(work, "revision", 1, i64::MAX)?;
    long(work, "attempts", 0, i64::from(u32::MAX))?;
    long(work, "next_fence", 1, i64::MAX)?;
    if let Some(lease) = nullable(work.get("lease"), Bson::as_document)? {
        fields(lease, &["holder", "fence", "expires_at"], &[])?;
        text(lease, "holder", 1, 256)?;
        long(lease, "fence", 1, i64::MAX)?;
        time(lease, "expires_at")?;
    }
    time(work, "ready_at")?;
    if nullable(work.get("completed_at"), Bson::as_str)?.is_some() {
        time(work, "completed_at")?;
    }
    let result = object(row, "result")?;
    fields(
        result,
        &[
            "agent_digest",
            "logs_digest",
            "agent_revision",
            "through_seq",
            "published_at",
        ],
        &[],
    )?;
    for key in ["agent_digest", "logs_digest"] {
        if !recovery_result_digest_size_matches(
            result.get_binary_generic(key).ok().map(|bytes| bytes.len()),
        ) {
            return Err(invalid());
        }
    }
    long(result, "agent_revision", 1, i64::MAX)?;
    long(result, "through_seq", 2, SEQUENCE)?;
    time(result, "published_at")
}

fn request(row: &Document) -> Checked {
    fields(
        row,
        &[
            "agent_id",
            "creation_key",
            "creation_fingerprint",
            "failure_seq",
            "requested_at",
        ],
        &[],
    )?;
    identity(row)?;
    long(row, "failure_seq", 2, SEQUENCE)?;
    time(row, "requested_at")
}

fn target(row: &Document) -> Checked {
    fields(
        row,
        &[
            "agent_id",
            "creation_key",
            "creation_fingerprint",
            "conversation_id",
            "conversation_generation",
            "runtime",
            "home_identity",
            "original_open",
            "active_turn",
            "input_sha256",
        ],
        &[],
    )?;
    identity(row)?;
    text(row, "conversation_id", 1, 512)?;
    long(row, "conversation_generation", 1, i64::MAX)?;
    text(row, "home_identity", 1, 16_384)?;
    digest(row, "input_sha256")?;
    if nullable(row.get("active_turn"), Bson::as_i64)?.is_some() {
        long(row, "active_turn", 1, SEQUENCE)?;
    }
    let runtime = object(row, "runtime")?;
    fields(
        runtime,
        &["runtime_id", "runtime_version", "bound_at"],
        &["boot_id", "provision_generation"],
    )?;
    text(runtime, "runtime_id", 1, 16_384)?;
    text(runtime, "runtime_version", 1, 16_384)?;
    time(runtime, "bound_at")?;
    // Runtime optionals use omission, never explicit BSON null.
    let boot = recovery_carrier_omittable(runtime.get("boot_id").map(Bson::as_str))
        .map_err(|()| invalid())?;
    if let Some(boot) = boot {
        if !recovery_carrier_text_fits(boot.chars().count(), 1, 32) {
            return Err(invalid());
        }
    }
    let generation =
        recovery_carrier_omittable(runtime.get("provision_generation").map(Bson::as_i64))
            .map_err(|()| invalid())?;
    if let Some(generation) = generation {
        if !recovery_carrier_long_fits(Some(generation), 1, i64::MAX) {
            return Err(invalid());
        }
    }
    let open = object(row, "original_open")?;
    fields(
        open,
        &["step", "operation_id", "request_sha256", "completed_at"],
        &[],
    )?;
    if !recovery_open_step_matches(text(open, "step", 1, 32)?) {
        return Err(invalid());
    }
    text(open, "operation_id", 1, 545)?;
    digest(open, "request_sha256")?;
    time(open, "completed_at")
}

fn identity(row: &Document) -> Checked {
    text(row, "agent_id", 1, 512)?;
    text(row, "creation_key", 1, 256)?;
    digest(row, "creation_fingerprint")
}

// formal: blocked — Check the actual BSON keys against the required and optional field sets. | BSON | Core Store proves recovery_carrier_fields_match. This function collects the keys of the document. | store::agent_capacity_recovery::records::tests::shape::capacity_recovery_decode_refuses_nested_extensions_and_oversize_fields
fn fields(row: &Document, required: &[&str], optional: &[&str]) -> Checked {
    let observed: Vec<_> = row.keys().map(String::as_str).collect();
    if !recovery_carrier_fields_match(&observed, required, optional) {
        return Err(invalid());
    }
    Ok(())
}

// formal: blocked — Qualify explicit null or the original typed BSON value. | BSON | Core Store proves recovery_carrier_nullable. This function tells an explicit null from a value of another type. | store::agent_capacity_recovery::records::tests::shape::capacity_recovery_decode_preserves_runtime_omission_and_rejects_null
fn nullable<'a, T>(
    value: Option<&'a Bson>,
    read: impl FnOnce(&'a Bson) -> Option<T>,
) -> Checked<Option<T>> {
    let field = match value {
        Some(Bson::Null) => NullableField::Null,
        observed => observed
            .and_then(read)
            .map_or(NullableField::Invalid, NullableField::Value),
    };
    recovery_carrier_nullable(field).map_err(|()| invalid())
}

fn object<'a>(row: &'a Document, key: &str) -> Checked<&'a Document> {
    row.get_document(key).map_err(|_| invalid())
}

// formal: blocked — Pass the original Unicode scalar count to the carrier text bounds. | BSON | Core Store proves recovery_carrier_text_fits. This function reads the string and counts its characters. | store::agent_capacity_recovery::records::tests::shape::capacity_recovery_decode_refuses_nested_extensions_and_oversize_fields
fn text<'a>(row: &'a Document, key: &str, min: usize, max: usize) -> Checked<&'a str> {
    let value = row.get_str(key).map_err(|_| invalid())?;
    if !recovery_carrier_text_fits(value.chars().count(), min, max) {
        return Err(invalid());
    }
    Ok(value)
}

// formal: blocked — Check the original signed BSON value against the exact carrier bounds. | BSON | Core Store proves recovery_carrier_long_fits. This function passes no value for a missing field or another number type. | store::agent_capacity_recovery::records::tests::shape::capacity_recovery_decode_refuses_numeric_bson_normalization
fn long(row: &Document, key: &str, min: i64, max: i64) -> Checked {
    if !recovery_carrier_long_fits(row.get_i64(key).ok(), min, max) {
        return Err(invalid());
    }
    Ok(())
}

// formal: blocked — Apply the canonical exact-length ASCII lowercase hexadecimal rule. | cross-crate call | Core Store proves lower_hex_64. This function passes it the bytes of the text. | store::agent_capacity_recovery::records::tests::shape::capacity_recovery_decode_refuses_nested_extensions_and_oversize_fields
fn hex(value: &str) -> bool {
    lower_hex_64(value.as_bytes())
}

fn digest(row: &Document, key: &str) -> Checked {
    if !hex(text(row, key, 64, 64)?) {
        return Err(invalid());
    }
    Ok(())
}

fn time(row: &Document, key: &str) -> Checked {
    if layer2_core::seconds_from_rfc3339(text(row, key, 20, 20)?).is_none() {
        return Err(invalid());
    }
    Ok(())
}
