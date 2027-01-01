verus! {
pub open spec fn catalog_flag_bytes() -> Seq<u8> {
    vstd::utf8::encode_utf8("--home-backup-catalog-export"@)
}

pub open spec fn catalog_prefix(value: Seq<char>) -> bool {
    let bytes = vstd::utf8::encode_utf8(value);
    let flag = catalog_flag_bytes();
    bytes.len() >= flag.len() && (forall |i:int| 0 <= i < flag.len() ==> #[trigger] bytes[i] == flag[i])
}

pub open spec fn catalog_route_rule(arguments: Seq<String>, result: bool) -> bool {
    result == (exists |i:int| 0 <= i < arguments.len() && catalog_prefix((#[trigger] arguments[i])@))
}

pub open spec fn catalog_invocation_rule(arguments: Seq<String>, result: Result<&str, &str>) -> bool {
    let exact = arguments.len() == 2 && arguments[0]@ == "--home-backup-catalog-export"@;
    match result {
        Ok(output) => exact && output@ == arguments[1]@,
        Err(error) => !exact && error@ == "catalog_export_usage"@,
    }
}

pub open spec fn catalog_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn catalog_hex_rule(bytes: Seq<u8>, length: usize, result: bool) -> bool {
    result == (bytes.len() == length && (forall |i:int| 0 <= i < bytes.len() ==> catalog_hex_byte(#[trigger] bytes[i])))
}

pub open spec fn catalog_identity_rule(source: Seq<u8>, executable: Seq<u8>, result: Result<(), &str>) -> bool {
    let valid = source.len() == 40 && executable.len() == 64
        && (forall |i:int| 0 <= i < source.len() ==> catalog_hex_byte(#[trigger] source[i]))
        && (forall |i:int| 0 <= i < executable.len() ==> catalog_hex_byte(#[trigger] executable[i]));
    match result {
        Ok(_) => valid,
        Err(error) => !valid && error@ == "catalog_export_identity_required"@,
    }
}

pub open spec fn catalog_executable_step_rule(total: u64, count: u64, result: Result<Option<u64>, &str>) -> bool {
    match result {
        Ok(None) => count == 0,
        Ok(Some(next)) => count != 0 && next == total + count && next <= 536_870_912,
        Err(error) => count != 0 && total + count > 536_870_912 && error@ == "catalog_export_executable_unavailable"@,
    }
}

pub open spec fn catalog_destination_rule(canonical_parent: bool, destination_absent: bool, result: Result<(), &str>) -> bool {
    match result {
        Ok(_) => canonical_parent && destination_absent,
        Err(error) => !(canonical_parent && destination_absent) && error@ == "catalog_export_private_new_file_required"@,
    }
}

pub open spec fn catalog_artifact_size_rule(size: usize, result: Result<(), &str>) -> bool {
    match result {
        Ok(_) => size <= 16_777_216,
        Err(error) => size > 16_777_216 && error@ == "catalog_export_output_invalid"@,
    }
}

pub open spec fn catalog_payload_digest_rule(claimed: Option<&str>, actual: &str, result: Result<(), &str>) -> bool {
    let exact = match claimed { Some(value) => value@ == actual@, None => false };
    match result {
        Ok(_) => exact,
        Err(error) => !exact && error@ == "catalog_export_output_invalid"@,
    }
}

pub open spec fn catalog_file_rule(regular: bool, mode: u32, links: u64, retained: (u64, u64), opened: (u64, u64), result: Result<(), &str>) -> bool {
    let same_private_file = regular && mode & 511 == 384 && links == 1 && retained == opened;
    match result {
        Ok(_) => same_private_file,
        Err(error) => !same_private_file && error@ == "catalog_export_publication_failed"@,
    }
}

pub open spec fn catalog_readback_rule(retained: Seq<u8>, expected: Seq<u8>, result: Result<(), &str>) -> bool {
    match result {
        Ok(_) => retained =~= expected,
        Err(error) => !(retained =~= expected) && error@ == "catalog_export_publication_failed"@,
    }
}

pub open spec fn catalog_command_effects_rule(result: CatalogCommandEffects) -> bool {
    result.timeout_seconds == 75 && result.selection_seconds == 5 && result.connect_seconds == 5
        && !result.retry_reads && !result.retry_writes && result.app_name@ == "cma-home-backup-catalog-export"@
        && result.readback_bytes == 16_777_217
}

pub open spec fn catalog_publication_receipt_rule<T>(artifact: T, payload: T, run: T, revision: T, executable: T, counts: T, result: CatalogPublicationReceipt<T>) -> bool {
    result.format.0@ == "format"@ && result.format.1@ == "home-backup-catalog-receipt-v1"@
        && result.fields[0].0@ == "artifact_sha256"@ && result.fields[0].1 == artifact
        && result.fields[1].0@ == "payload_sha256"@ && result.fields[1].1 == payload
        && result.fields[2].0@ == "run_sha256"@ && result.fields[2].1 == run
        && result.fields[3].0@ == "source_revision_claim"@ && result.fields[3].1 == revision
        && result.fields[4].0@ == "executable_sha256"@ && result.fields[4].1 == executable
        && result.fields[5].0@ == "counts"@ && result.fields[5].1 == counts
}
}
