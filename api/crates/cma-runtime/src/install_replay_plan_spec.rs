use crate::enforcement::same_bytes;
use crate::install_state_rules::same_install_request;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn install_id_nonblank(id: Seq<char>, count: int) -> bool {
        exists |i: int| 0 <= i < count && !(#[trigger] id[i]).is_whitespace()
    }

    pub open spec fn install_id_control(id: Seq<char>, count: int) -> bool {
        exists |i: int| 0 <= i < count && install_control_scalar(#[trigger] id[i])
    }

    pub open spec fn install_control_scalar(scalar: char) -> bool {
        scalar as u32 <= 0x1f || 0x7f <= scalar as u32 <= 0x9f
    }

    pub open spec fn install_id_scan(id: Seq<char>, remaining: Seq<char>, nonblank: bool, control: bool) -> bool {
        let consumed = id.len() - remaining.len();
        &&& 0 <= consumed <= id.len()
        &&& remaining =~= id.skip(consumed)
        &&& nonblank == install_id_nonblank(id, consumed)
        &&& control == install_id_control(id, consumed)
    }

    pub open spec fn install_operation_id_rule(id: &str, result: bool) -> bool {
        result <==> id.spec_bytes().len() <= 256
            && install_id_nonblank(id@, id@.len() as int)
            && !install_id_control(id@, id@.len() as int)
    }

    pub open spec fn install_request_digest_rule(stored: Seq<u8>, computed: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(stored, computed)
    }

    pub open spec fn install_begin_rule<R>(retained: Option<R>, result: InstallBegin<R>) -> bool {
        &&& (result is Claim <==> retained.is_none())
        &&& match result {
            InstallBegin::Replay(record) => retained == Some(record),
            InstallBegin::Claim => true,
        }
    }

    pub open spec fn ordinary_install_replay_rule(
        phase: crate::admission::InstallPhase,
        retained: Option<InstallRequestView>,
        requested: InstallRequestView,
        result: crate::admission::InstallAction,
    ) -> bool {
        use crate::admission::{InstallAction, InstallPhase};
        let same = retained.is_some() && same_install_request(retained.unwrap(), requested);
        &&& (result == InstallAction::ModeConflict <==> phase == InstallPhase::Inherited)
        &&& (result == InstallAction::Mismatch <==> phase != InstallPhase::Inherited && !same)
        &&& (result == InstallAction::InProgress <==> phase == InstallPhase::Started && same)
        &&& (result == InstallAction::ReturnReceipt <==> phase == InstallPhase::Completed && same)
        &&& (result == InstallAction::ReturnFailure <==> phase == InstallPhase::Failed && same)
        &&& (result == InstallAction::Unknown <==> phase == InstallPhase::Indeterminate && same)
    }

    pub open spec fn install_execution_rule<R, E>(
        observed: Result<R, (E, bool)>, result: InstallExecution<R, E>,
    ) -> bool {
        &&& (result is Completed <==> observed.is_ok())
        &&& (result is Indeterminate <==> match observed { Err((_, retryable)) => retryable, _ => false })
        &&& (result is Failed <==> match observed { Err((_, retryable)) => !retryable, _ => false })
        &&& match result {
            InstallExecution::Completed(receipt) => observed == Ok(receipt),
            InstallExecution::Failed(error) => observed == Err((error, false)),
            InstallExecution::Indeterminate => true,
        }
    }

    pub open spec fn setup_checkout_scope_rule(
        operation: Seq<u8>,
        parent: Option<&[crate::filesystem_rules::PathPart]>,
        checkout: Seq<crate::filesystem_rules::PathPart>,
        name: Option<&[u8]>,
        result: bool,
    ) -> bool {
        result <==> crate::enforcement::lowercase_hex(operation, 64)
            && parent.is_some() && name.is_some()
            && parent.unwrap()@.len() == checkout.len()
            && crate::filesystem_rules::path_window(parent.unwrap()@, 0, checkout, 0, checkout.len() as int)
            && crate::decisions::safe_component_name(name.unwrap(), true)
    }

    pub open spec fn setup_finish_rule<P>(outcome: SetupResult, namespace: bool, baseline: Option<P>, result: SetupFinish<P>) -> bool {
        let requires_baseline = outcome == SetupResult::Completed && namespace && baseline.is_some();
        &&& (result is WaitForExplicitJoin <==> outcome == SetupResult::TerminalFailure)
        &&& (result is CheckSiblingProcesses <==> requires_baseline)
        &&& (result is RemoveActive <==> outcome != SetupResult::TerminalFailure && !requires_baseline)
        &&& match result {
            SetupFinish::CheckSiblingProcesses(saved) => baseline == Some(saved),
            _ => true,
        }
    }

    pub open spec fn setup_worker_finality_rule<E>(observed: Result<(), (E, bool)>, result: Result<(), E>) -> bool {
        match observed {
            Err((error, true)) => result == Err(error),
            _ => result == Ok(()),
        }
    }

    pub open spec fn detached_setup_join_rule(pid: u32, result: bool) -> bool {
        result <==> pid == 1
    }

    pub open spec fn setup_snapshot_needed_rule(commands: usize, result: bool) -> bool {
        result <==> commands > 0
    }

    pub open spec fn install_hash_header_rule(
        timeout: u64, total: u64, output: u32, count: usize, result: [InstallHashField; 5],
    ) -> bool {
        let bounded = if count > u32::MAX { u32::MAX } else { count as u32 };
        &&& (match result@[0] {
            InstallHashField::Domain(domain) => same_bytes(domain@, b"chrono.install.request.v2\0"@),
            _ => false,
        })
        &&& result@[1] == InstallHashField::Long(timeout)
        &&& result@[2] == InstallHashField::Long(total)
        &&& result@[3] == InstallHashField::Short(output)
        &&& result@[4] == InstallHashField::Short(bounded)
    }

    pub open spec fn setup_registry_admission_rule<T>(active: Option<T>, result: bool) -> bool {
        result <==> active.is_none()
    }

    pub open spec fn setup_process_snapshot_rule<P, E>(observed: Result<P, E>, empty: P, result: (P, Option<E>)) -> bool {
        match observed {
            Ok(processes) => result == (processes, None),
            Err(error) => result == (empty, Some(error)),
        }
    }

    pub open spec fn setup_namespace_inputs_rule<S, P>(supported: bool, siblings: S, baseline: P, result: Option<(S, P)>) -> bool {
        &&& (result == Some((siblings, baseline)) <==> supported)
        &&& (result.is_none() <==> !supported)
    }
}
