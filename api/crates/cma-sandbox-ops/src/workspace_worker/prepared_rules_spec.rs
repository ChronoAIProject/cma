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

pub open spec fn prepared_publication_inputs_rule<Execution>(
    workspace_id: &str,
    execution: Option<Execution>,
    inputs: Option<(Execution, PreparedOperationNames)>,
) -> bool {
    match inputs {
        None => execution.is_none(),
        Some((retained, names)) => execution == Some(retained)
            && names.prepare@ == "workspace:"@ + workspace_id@ + ":prepare:v1"@
            && names.setup@ == "workspace:"@ + workspace_id@ + ":setup:v1"@,
    }
}

pub open spec fn prepared_publication_rule(source: PreparedPublicationSource, preparation_count: usize, credential_count: usize, prepare_receipt: bool, setup_receipt: bool, result: bool) -> bool {
    result == ((source, preparation_count, credential_count, prepare_receipt, setup_receipt)
        == (PreparedPublicationSource::Empty, 0usize, 0usize, true, true))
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

pub open spec fn prepared_commit_text(commit: &str) -> bool {
    workspace_commit_rule(vstd::utf8::encode_utf8(commit@), true)
}

pub open spec fn prepared_tree_rule(name: &str, path: &str, observed_name: &str, observed_path: &str, resolved: &str, source: PreparedSource<'_>, recorded: Option<&str>, result: bool) -> bool {
    let evidence = prepared_commit_value(recorded);
    let source_valid = match recorded {
        Some(commit) => prepared_commit_text(commit),
        None => false,
    };
    let acceptable = match source {
        PreparedSource::UnpinnedRepository => source_valid,
        PreparedSource::ConnectedRepository(reference) => source_valid && evidence == prepared_commit_value(reference),
        PreparedSource::PublicSnapshot(commit) => evidence == Some(commit@),
        PreparedSource::NoSourceCommit => evidence.is_none(),
    };
    result == (acceptable && prepared_commit_text(resolved) && (name@, path@) == (observed_name@, observed_path@))
}

pub open spec fn prepared_receive_rule(request: &WorkspaceRequest, path: &str, receipt: PreparedTreeReceipt<'_>, result: bool) -> bool {
    let evidence = prepared_commit_value(receipt.source_commit);
    let qualified_source = match request.source {
        WorkspaceSource::RepositorySnapshot { reference, .. } => {
            let valid_commit = match receipt.source_commit {
                Some(commit) => prepared_commit_text(commit),
                None => false,
            };
            let reference = match reference {
                Some(reference) => Some(reference@),
                None => None,
            };
            valid_commit && (request.repository_connection_id.is_none() || evidence == reference)
        },
        WorkspaceSource::PublicRepositorySnapshot { commit, .. } => evidence == Some(commit@),
        _ => evidence.is_none(),
    };
    let requested = (request.operation_id@, request.request_sha256@, request.workspace_id@, request.name@, path@);
    let observed = (receipt.key.operation_id@, receipt.key.request_sha256@, receipt.key.workspace_id@, receipt.name@, receipt.path@);
    result == (requested == observed && prepared_commit_text(receipt.resolved_commit) && qualified_source)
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

pub open spec fn prepared_command_at(position: int, command: CommandReceipt) -> bool {
    command.index as int == position % 0x1_0000_0000 && command.exit_code == 0
        && workspace_hex_sequence(vstd::utf8::encode_utf8(command.stdout_sha256@), 64)
        && workspace_hex_sequence(vstd::utf8::encode_utf8(command.stderr_sha256@), 64)
}

pub open spec fn prepared_setup_rule(
    request: &WorkspaceSetupRequest,
    observed: WorkspaceReceiptKey<'_>,
    commands: &[CommandReceipt],
    result: bool,
) -> bool {
    let matching_key = (request.operation_id@, request.request_sha256@, request.workspace_id@)
        == (observed.operation_id@, observed.request_sha256@, observed.workspace_id@);
    let complete = commands@.len() == request.commands@.len();
    let qualified = forall |i: int| 0 <= i < commands@.len() ==> prepared_command_at(i, #[trigger] commands@[i]);
    result == (matching_key && complete && qualified)
}

}
