use crate::{valid_ref, ValidationError as Error};

const MAX_IDEMPOTENCY_KEY_BYTES: usize = 200;
const MAX_DISPLAY_NAME_BYTES: usize = 200;
const MAX_EVIDENCE_REF_BYTES: usize = 512;
const DEFAULT_LIST_APPS_LIMIT: u32 = 50;
const MAX_LIST_APPS_LIMIT: u32 = 100;

pub fn validate_idempotency_key(key: &str) -> Result<(), Error> {
    if key.is_empty()
        || key.len() > MAX_IDEMPOTENCY_KEY_BYTES
        || !key.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn validate_display_name(display_name: &str) -> Result<(), Error> {
    if display_name.trim().is_empty()
        || display_name.len() > MAX_DISPLAY_NAME_BYTES
        || display_name.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn validate_evidence_ref(evidence_ref: &str) -> Result<(), Error> {
    if evidence_ref.trim().is_empty()
        || evidence_ref.len() > MAX_EVIDENCE_REF_BYTES
        || evidence_ref.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn validate_list_apps_query(after: Option<&str>, limit: Option<u32>) -> Result<u32, Error> {
    let limit = limit.unwrap_or(DEFAULT_LIST_APPS_LIMIT);
    if !(1..=MAX_LIST_APPS_LIMIT).contains(&limit) || after.is_some_and(|cursor| !valid_ref(cursor))
    {
        return Err(Error::Invalid);
    }
    Ok(limit)
}

pub fn validate_update_app_input(expected_version: u64, display_name: &str) -> Result<(), Error> {
    if expected_version == 0 {
        return Err(Error::Invalid);
    }
    validate_display_name(display_name)
}

pub fn validate_verify_app_input(expected_version: u64, evidence_ref: &str) -> Result<(), Error> {
    if expected_version == 0 {
        return Err(Error::Invalid);
    }
    validate_evidence_ref(evidence_ref)
}

pub fn validate_retire_app_input(expected_version: u64) -> Result<(), Error> {
    if expected_version == 0 {
        return Err(Error::Invalid);
    }
    Ok(())
}
