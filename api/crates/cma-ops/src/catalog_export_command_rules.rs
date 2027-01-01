#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("catalog_export_command_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CATALOG_FLAG: &str = "--home-backup-catalog-export";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CATALOG_OUTPUT: usize = 16 * 1024 * 1024;

/// Recognize the catalog command even when its argument list will later be refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_route_rule(arguments@, result)))]
pub fn catalog_route(arguments: &[String]) -> bool {
    let flag = CATALOG_FLAG.as_bytes();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= arguments.len(), flag@ == catalog_flag_bytes(), forall |i:int| 0 <= i < index ==> !catalog_prefix(arguments@[i]@), decreases arguments.len() - index))]
    while index < arguments.len() {
        let argument = arguments[index].as_str().as_bytes();
        if argument.len() >= flag.len() {
            let mut offset = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(invariant offset <= flag.len() <= argument.len(), flag@ == catalog_flag_bytes(), forall |i:int| 0 <= i < offset ==> argument@[i] == flag@[i], decreases flag.len() - offset))]
            while offset < flag.len() && argument[offset] == flag[offset] {
                offset += 1;
            }
            if offset == flag.len() {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// A catalog invocation accepts exactly the flag followed by one destination.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_invocation_rule(arguments@, result)))]
pub fn catalog_invocation(arguments: &[String]) -> Result<&str, &'static str> {
    if arguments.len() == 2 && arguments[0].as_str() == CATALOG_FLAG {
        Ok(arguments[1].as_str())
    } else {
        Err("catalog_export_usage")
    }
}

/// Check the original lowercase ASCII hexadecimal representation and exact size.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_hex_rule(bytes@, length, result)))]
pub fn catalog_hex(bytes: &[u8], length: usize) -> bool {
    bytes.len() == length
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == catalog_hex_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

/// Identity requires both original claims to use their distinct fixed widths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_identity_rule(source@, executable@, result)))]
pub fn catalog_identity(source: &[u8], executable: &[u8]) -> Result<(), &'static str> {
    if catalog_hex(source, 40) && catalog_hex(executable, 64) {
        Ok(())
    } else {
        Err("catalog_export_identity_required")
    }
}

/// Stop at EOF and charge every nonempty executable chunk before hashing it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_executable_step_rule(total, count, result)))]
pub fn catalog_executable_step(total: u64, count: u64) -> Result<Option<u64>, &'static str> {
    if count == 0 {
        return Ok(None);
    }
    match total.checked_add(count) {
        Some(next) if next <= 512 * 1024 * 1024 => Ok(Some(next)),
        _ => Err("catalog_export_executable_unavailable"),
    }
}

/// A private output needs its original parent and an absent destination.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_destination_rule(canonical_parent, destination_absent, result)))]
pub fn catalog_destination(
    canonical_parent: bool,
    destination_absent: bool,
) -> Result<(), &'static str> {
    if canonical_parent && destination_absent {
        Ok(())
    } else {
        Err("catalog_export_private_new_file_required")
    }
}

/// Bound the complete artifact before hashing its payload or creating its file.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_artifact_size_rule(size, result)))]
pub fn catalog_artifact_size(size: usize) -> Result<(), &'static str> {
    if size <= MAX_CATALOG_OUTPUT {
        Ok(())
    } else {
        Err("catalog_export_output_invalid")
    }
}

/// Require the envelope field to be a string equal to the digest of its original payload bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_payload_digest_rule(claimed, actual, result)))]
pub fn catalog_payload_digest(claimed: Option<&str>, actual: &str) -> Result<(), &'static str> {
    match claimed {
        Some(value) if value == actual => Ok(()),
        _ => Err("catalog_export_output_invalid"),
    }
}

/// The retained private file must be the single-link regular file that was opened.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_file_rule(regular, mode, links, retained, opened, result)))]
pub fn catalog_file(
    regular: bool,
    mode: u32,
    links: u64,
    retained: (u64, u64),
    opened: (u64, u64),
) -> Result<(), &'static str> {
    if regular
        && mode & 0o777 == 0o600
        && links == 1
        && retained.0 == opened.0
        && retained.1 == opened.1
    {
        Ok(())
    } else {
        Err("catalog_export_publication_failed")
    }
}

/// A receipt requires the published bytes to match exactly, including length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_readback_rule(retained@, expected@, result)))]
pub fn catalog_readback(retained: &[u8], expected: &[u8]) -> Result<(), &'static str> {
    if retained.len() != expected.len() {
        return Err("catalog_export_publication_failed");
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= expected.len(), retained.len() == expected.len(), forall |i:int| 0 <= i < index ==> retained@[i] == expected@[i], decreases expected.len() - index))]
    while index < expected.len() {
        if retained[index] != expected[index] {
            return Err("catalog_export_publication_failed");
        }
        index += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogCommandEffects {
    pub timeout_seconds: u64,
    pub selection_seconds: u64,
    pub connect_seconds: u64,
    pub retry_reads: bool,
    pub retry_writes: bool,
    pub app_name: &'static str,
    pub readback_bytes: u64,
}

/// Preserve the time, driver settings and bounded file read of the original command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_command_effects_rule(result)))]
pub fn catalog_command_effects() -> CatalogCommandEffects {
    CatalogCommandEffects {
        timeout_seconds: 75,
        selection_seconds: 5,
        connect_seconds: 5,
        retry_reads: false,
        retry_writes: false,
        app_name: "cma-home-backup-catalog-export",
        readback_bytes: MAX_CATALOG_OUTPUT as u64 + 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogPublicationReceipt<T> {
    pub format: (&'static str, &'static str),
    pub fields: [(&'static str, T); 6],
}

/// Bind the receipt's fixed format and each original digest, identity and count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalog_publication_receipt_rule(artifact, payload, run, revision, executable, counts, result)))]
pub fn catalog_publication_receipt<T>(
    artifact: T,
    payload: T,
    run: T,
    revision: T,
    executable: T,
    counts: T,
) -> CatalogPublicationReceipt<T> {
    CatalogPublicationReceipt {
        format: ("format", "home-backup-catalog-receipt-v1"),
        fields: [
            ("artifact_sha256", artifact),
            ("payload_sha256", payload),
            ("run_sha256", run),
            ("source_revision_claim", revision),
            ("executable_sha256", executable),
            ("counts", counts),
        ],
    }
}
