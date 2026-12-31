verus! {

pub open spec fn prepared_transfer_rule(profile_index: Option<u16>, recovering: bool, result: bool) -> bool {
    result == ((profile_index, recovering) == (Some(0u16), false))
}

pub open spec fn prepared_observation_rule(observed: ObservedRuntime<'_>, handle: &str, sandbox_id: &str, generation: Option<u64>, has_boot: bool, result: bool) -> bool {
    let claimed = (handle@, sandbox_id@, generation);
    let actual = (observed.handle@, observed.sandbox_id@, Some(observed.generation));
    result == (actual == claimed && (observed.running, has_boot) == (true, true))
}

pub open spec fn prepared_readiness_rule(process_matches: Option<bool>, installed: bool, credentialed: bool, restoring: bool, result: PreparedReadiness) -> bool {
    (result == PreparedReadiness::InvalidIdentity) == process_matches.is_none()
    && (result == PreparedReadiness::Ready) == (
        process_matches == Some(true) && (installed, credentialed, restoring) == (true, true, false)
    )
}

pub open spec fn prepared_publication_rule(empty: bool, preparation_count: usize, credential_count: usize, prepare_receipt: bool, setup_receipt: bool, result: bool) -> bool {
    result == ((empty, preparation_count, credential_count, prepare_receipt, setup_receipt) == (true, 0usize, 0usize, true, true))
}

pub open spec fn prepared_receipt_key_rule(expected: WorkspaceReceiptKey<'_>, observed: WorkspaceReceiptKey<'_>, result: bool) -> bool {
    result == ((expected.operation_id@, expected.request_sha256@, expected.workspace_id@)
        == (observed.operation_id@, observed.request_sha256@, observed.workspace_id@))
}

pub open spec fn prepared_commit_value(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(commit) => Some(commit@),
        None => None,
    }
}

pub open spec fn prepared_tree_rule(name: &str, path: &str, observed_name: &str, observed_path: &str, resolved_valid: bool, source: PreparedSource<'_>, recorded: Option<&str>, source_valid: bool, result: bool) -> bool {
    let evidence = prepared_commit_value(recorded);
    let acceptable = match source {
        PreparedSource::UnpinnedRepository => source_valid && evidence.is_some(),
        PreparedSource::ConnectedRepository(reference) => source_valid && evidence.is_some() && evidence == prepared_commit_value(reference),
        PreparedSource::PublicSnapshot(commit) => evidence == Some(commit@),
        PreparedSource::NoSourceCommit => evidence.is_none(),
    };
    result == (acceptable && resolved_valid && (name@, path@) == (observed_name@, observed_path@))
}

pub open spec fn workspace_hex_digit(byte: u8) -> bool {
    (0x30 <= byte <= 0x39) || (0x41 <= byte <= 0x46) || (0x61 <= byte <= 0x66)
}

pub open spec fn workspace_hex_sequence(value: Seq<u8>, bytes: int) -> bool {
    value.len() == bytes
        && forall |i: int| 0 <= i < value.len() ==> workspace_hex_digit(#[trigger] value[i])
}

pub open spec fn workspace_hex_rule(value: &[u8], length: usize, result: bool) -> bool {
    result == workspace_hex_sequence(value@, length as int)
}

pub open spec fn workspace_commit_rule(value: Seq<u8>, result: bool) -> bool {
    result == (workspace_hex_sequence(value, 40) || workspace_hex_sequence(value, 64))
}

pub open spec fn workspace_sha256_rule(value: Seq<u8>, result: bool) -> bool {
    result == workspace_hex_sequence(value, 64)
}

pub open spec fn prepared_command_count_rule(requested: usize, reported: usize, result: bool) -> bool {
    result == (reported == requested)
}

pub open spec fn prepared_command_rule(position: usize, index: u32, exit_code: i32, stdout: Seq<u8>, stderr: Seq<u8>, result: bool) -> bool {
    // Preserve the wire index's existing modulo conversion.
    result == (index as int == position as int % 0x1_0000_0000
        && exit_code == 0 && workspace_hex_sequence(stdout, 64) && workspace_hex_sequence(stderr, 64))
}

}
