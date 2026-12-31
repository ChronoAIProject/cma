use crate::enforcement::{matches_at, same_bytes};
use vstd::prelude::*;

verus! {
    pub open spec fn install_name_byte(byte: u8) -> bool {
        b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z'
            || byte == b'.' || byte == b'-'
    }

    pub open spec fn install_filename_rule(name: Seq<u8>, result: Option<InstallFile>) -> bool {
        let canonical = same_bytes(name, b"install-v2.json"@);
        let temporary = name.len() <= 128 && matches_at(name, b".install-"@, 0)
            && matches_at(name, b".tmp"@, name.len() - 4)
            && (forall |i: int| 0 <= i < name.len() ==> install_name_byte(#[trigger] name[i]));
        &&& (result == Some(InstallFile::Canonical) <==> canonical)
        &&& (result == Some(InstallFile::Temporary) <==> temporary && !canonical)
        &&& (result.is_none() <==> !canonical && !temporary)
    }

    pub open spec fn install_entry_bound_rule(index: usize, result: bool) -> bool {
        result <==> index + 1 != 33
    }

    pub open spec fn install_file_bound_rule(regular: bool, size: u64, result: bool) -> bool {
        result <==> regular && size <= 2097152
    }

    pub open spec fn install_byte_bound_rule(size: u64, result: bool) -> bool {
        result <==> size <= 2097152
    }

    pub open spec fn install_staged_suffix_rule(encoded: Seq<u8>, written: Seq<u8>, result: Option<usize>) -> bool {
        &&& (result.is_some() <==> matches_at(encoded, written, 0))
        &&& (result.is_some() ==> result.unwrap() == written.len())
    }

    pub open spec fn install_initial_rule(phase: InstallPhase, result: bool) -> bool {
        result <==> phase == InstallPhase::Started
    }

    pub open spec fn install_terminal_rule(phase: InstallPhase, result: bool) -> bool {
        result <==> phase != InstallPhase::Started
    }

    pub open spec fn install_recovery_rule<R, I>(
        record: Option<InstallRecoveryInput<R, I>>,
        result: InstallRecovery<R, I>,
    ) -> bool {
        &&& (result is Absent <==> record.is_none())
        &&& (result is Completed <==> record == Some(InstallRecoveryInput::Completed))
        &&& (result is Terminal <==> record == Some(InstallRecoveryInput::Failed)
            || record == Some(InstallRecoveryInput::Indeterminate))
        &&& (forall |request: R| result == InstallRecovery::MarkIndeterminate(request)
            <==> record == Some(InstallRecoveryInput::Started(request)))
        &&& (forall |receipt: I| result == InstallRecovery::Inherited(receipt)
            <==> record == Some(InstallRecoveryInput::Inherited(receipt)))
    }

    pub open spec fn legacy_partial_decode_rule(recover: bool, kind: InstallFile, eof: bool, result: bool) -> bool {
        result <==> recover && kind == InstallFile::Temporary && eof
    }

    pub open spec fn legacy_partial_discard_rule(phase: InstallPhase, found: Seq<u8>, intended: Seq<u8>, result: bool) -> bool {
        result <==> phase == InstallPhase::Started && same_bytes(found, intended)
    }

    pub open spec fn same_install_request(left: InstallRequestView, right: InstallRequestView) -> bool {
        &&& (left.timeout, left.total_timeout, left.output_limit)
            == (right.timeout, right.total_timeout, right.output_limit)
        &&& same_bytes(left.operation@, right.operation@)
        &&& same_bytes(left.digest@, right.digest@)
        &&& left.commands@.len() == right.commands@.len()
        &&& (forall |i: int| 0 <= i < left.commands@.len() ==> (#[trigger] left.commands@[i])@ == right.commands@[i]@)
    }

    pub open spec fn install_request_match_rule(left: InstallRequestView, right: InstallRequestView, result: bool) -> bool {
        result <==> same_install_request(left, right)
    }

    pub open spec fn install_replacement_request_rule(current: Option<InstallRequestView>, candidate: Option<InstallRequestView>, phase: InstallPhase, result: bool) -> bool {
        result <==> phase != InstallPhase::Started && current.is_some() && candidate.is_some()
            && same_install_request(current.unwrap(), candidate.unwrap())
    }

    pub open spec fn same_install_command(left: SetupCommand, right: SetupCommand) -> bool {
        (left.index, left.exit_code) == (right.index, right.exit_code)
            && same_bytes(left.stdout@, right.stdout@) && same_bytes(left.stderr@, right.stderr@)
    }

    pub open spec fn install_command_match_rule(left: Seq<SetupCommand>, right: Seq<SetupCommand>, result: bool) -> bool {
        result <==> left.len() == right.len()
            && (forall |i: int| 0 <= i < left.len() ==> same_install_command(#[trigger] left[i], right[i]))
    }

    pub open spec fn same_install_outcome(left: InstallOutcomeView, right: InstallOutcomeView) -> bool {
        use InstallOutcomeView::*;
        match (left, right) {
            (Started, Started) | (Indeterminate, Indeterminate) => true,
            (Completed { operation, digest, commands }, Completed {
                operation: other_operation, digest: other_digest, commands: other_commands
            }) => same_bytes(operation@, other_operation@) && same_bytes(digest@, other_digest@)
                && install_command_match_rule(commands@, other_commands@, true),
            (Failed { code, detail, retryable }, Failed {
                code: other_code, detail: other_detail, retryable: other_retryable
            }) => retryable == other_retryable && same_bytes(code@, other_code@)
                && same_bytes(detail@, other_detail@),
            (Inherited { operation, digest, restore_digest, installation_inherited }, Inherited {
                operation: other_operation, digest: other_digest, restore_digest: other_restore_digest,
                installation_inherited: other_installation_inherited
            }) => installation_inherited == other_installation_inherited
                && same_bytes(operation@, other_operation@) && same_bytes(digest@, other_digest@)
                && same_bytes(restore_digest@, other_restore_digest@),
            _ => false,
        }
    }

    pub open spec fn install_outcome_match_rule(left: InstallOutcomeView, right: InstallOutcomeView, result: bool) -> bool {
        result <==> same_install_outcome(left, right)
    }
    pub open spec fn same_install_record(left: InstallRecordView, right: InstallRecordView) -> bool {
        &&& left.version == right.version
        &&& same_bytes(left.sandbox@, right.sandbox@)
        &&& left.request.is_some() == right.request.is_some()
        &&& (left.request.is_some() && right.request.is_some()
            ==> same_install_request(left.request.unwrap(), right.request.unwrap()))
        &&& same_install_outcome(left.outcome, right.outcome)
    }

    pub open spec fn install_record_match_rule(left: InstallRecordView, right: InstallRecordView, result: bool) -> bool {
        result <==> same_install_record(left, right)
    }

    pub open spec fn install_reconcile_rule(current: InstallRecordView, staged: InstallRecordView, result: InstallReconcile) -> bool {
        &&& (result == InstallReconcile::Promote <==> current.outcome is Started)
        &&& (result == InstallReconcile::DiscardDuplicate <==> !(current.outcome is Started)
            && same_install_record(current, staged))
        &&& (result == InstallReconcile::Conflict <==> !(current.outcome is Started)
            && !same_install_record(current, staged))
    }
}
