//! Lossless extended metadata. Unknown or changing attributes refuse capture.
use super::attributes_policy::{
    archive_attribute_order, attribute_slot_available, bounded_attribute_bytes,
    exact_attribute_read, next_attribute_name,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::ffi::{CStr, CString};

const INVALID: &str = "archive source is unavailable, unsupported or changed";

// formal: core — Apply the checked xattr limits, observed reads, name traversal and encoded ordering. | archive_source::attributes_policy::archive_attribute_order
pub fn read(
    path: &CStr,
    list: impl Fn(&CStr, Option<&mut [u8]>) -> isize,
    get: impl Fn(&CStr, &CStr, Option<&mut [u8]>) -> isize,
) -> Result<Vec<(String, String)>, &'static str> {
    let observed_size = list(path, None);
    let (size, _) = bounded_attribute_bytes(0, observed_size).ok_or(INVALID)?;
    let mut names = vec![0u8; size];
    let actual = list(path, Some(&mut names));
    if !exact_attribute_read(size, actual) {
        return Err(INVALID);
    }
    let mut result = Vec::new();
    let mut total = 0;
    let mut cursor = 0;
    while let Some((start, end)) = next_attribute_name(&names, cursor) {
        let name = &names[start..end];
        cursor = end;
        if !attribute_slot_available(result.len()) {
            return Err(INVALID);
        }
        let key = CString::new(name).map_err(|_| INVALID)?;
        let observed_size = get(path, &key, None);
        let (size, updated_total) = bounded_attribute_bytes(total, observed_size).ok_or(INVALID)?;
        total = updated_total;
        let mut value = vec![0u8; size];
        let actual = get(path, &key, Some(&mut value));
        if !exact_attribute_read(size, actual) {
            return Err(INVALID);
        }
        result.push((STANDARD.encode(name), STANDARD.encode(value)));
    }
    result.sort_by(|(left_name, left_value), (right_name, right_value)| {
        archive_attribute_order(
            left_name.as_bytes(),
            left_value.as_bytes(),
            right_name.as_bytes(),
            right_value.as_bytes(),
        )
    });
    Ok(result)
}
