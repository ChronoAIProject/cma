use crate::enforcement::{lowercase_hex, same_bytes};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn github_route_rule(selector: Seq<u8>, named: bool, catalog: Seq<u8>, service: Seq<u8>, result: bool) -> bool {
        result <==> (named && same_bytes(selector, b"api-github"@))
            || (!named && (same_bytes(selector, catalog) || same_bytes(selector, service)))
    }

    pub open spec fn scope_control_at(id: Seq<u8>, at: int) -> bool {
        id[at] < 32 || id[at] == 127 || (at + 1 < id.len() && id[at] == 194 && 128 <= id[at + 1] <= 159)
    }

    pub open spec fn mutation_scope_id_rule(id: Seq<u8>, result: bool) -> bool {
        result <==> 1 <= id.len() <= 256
            && (forall|at: int| 0 <= at < id.len() ==> !#[trigger] scope_control_at(id, at))
    }

    pub open spec fn mutation_envelope_rule(origin: u64, accepted: u64, operation: Seq<u8>, action_length: usize, result: bool) -> bool {
        result <==> lowercase_hex(operation, 64) && 1 <= action_length <= 64 && 1 <= origin <= accepted
    }

    pub open spec fn descendants_code_rule(descendants: Descendants, result: i64) -> bool {
        &&& (result == 0 <==> descendants == Descendants::Preserve)
        &&& (result == 1 <==> descendants == Descendants::Invalidate)
        &&& (result == 2 <==> descendants == Descendants::ActivateOnSuccess)
    }

    pub open spec fn workspace_admission_rule(workspace: bool, descendants: Descendants, result: Option<bool>) -> bool {
        &&& (result.is_some() <==> workspace && descendants != Descendants::Preserve)
        &&& (result == Some(true) <==> workspace && descendants == Descendants::Invalidate)
    }

    pub open spec fn home_binding_rule(disk: (u8, &[u8], &[u8]), expected: (u8, &[u8], &[u8]), generation: u64, restore: Option<&[u8]>, result: bool) -> bool {
        result <==> generation > 0
            && (restore.is_some() ==> lowercase_hex(restore.unwrap()@, 64))
            && disk.0 == expected.0 && same_bytes(disk.1@, expected.1@) && same_bytes(disk.2@, expected.2@)
    }

    pub open spec fn install_record_identity_rule(disk: (u8, &[u8]), expected: (u8, &[u8]), result: bool) -> bool {
        result <==> disk.0 == expected.0 && same_bytes(disk.1@, expected.1@)
    }

    pub open spec fn install_receipt_identity_rule(disk: (&[u8], &[u8], usize), expected: (&[u8], &[u8], usize), result: bool) -> bool {
        result <==> disk.2 == expected.2 && same_bytes(disk.1@, expected.1@) && same_bytes(disk.0@, expected.0@)
    }
    pub open spec fn admission_fence_present_rule(accepted: u64, result: bool) -> bool {
        result <==> accepted >= 1
    }

    pub open spec fn admission_fence_rule(accepted: u64, scoped: u64, historical: Option<u64>, result: Option<u64>) -> bool {
        &&& (result.is_none() <==> accepted >= scoped && (historical.is_some() ==> accepted >= historical.unwrap()))
        &&& (accepted < scoped ==> result == Some(scoped))
        &&& (accepted >= scoped && historical.is_some() && accepted < historical.unwrap() ==> result == historical)
    }

    pub open spec fn parent_barriers_rule(
        scope: LedgerScope, top: Option<Option<(i64, bool)>>, workspace: Option<Option<(i64, bool)>>,
        result: ParentRead,
    ) -> bool {
        let root = scope == LedgerScope::Sandbox;
        let nested = scope is AgentSlot;
        let first = match top { Some(row) => row, None => None };
        let second = match workspace { Some(row) => row, None => None };
        let live = !root && top.is_some() && !(first.is_some() && first.unwrap().1);
        let lower = live && nested && workspace.is_some();
        &&& (result == ParentRead::Sandbox <==> !root && top.is_none())
        &&& (result is Workspace <==> live && nested && workspace.is_none())
        &&& (result is Workspace ==> match (result, scope) {
            (ParentRead::Workspace(request), LedgerScope::AgentSlot(wanted)) => request == wanted,
            _ => false,
        })
        &&& (result == ParentRead::Superseded <==> (!root && first.is_some() && first.unwrap().1)
                || (lower && second.is_some() && second.unwrap().1))
        &&& (match result {
            ParentRead::Ready(root_rank, local_rank) => {
                &&& root_rank == (if root || first.is_none() { 0 } else { first.unwrap().0 })
                &&& local_rank == (if !nested || second.is_none() { 0 } else { second.unwrap().0 })
            }
            _ => true,
        })
    }

    pub open spec fn receipt_admission_rule(
        fresh: bool, origin: u64, watermark: Option<u64>, descendants: Descendants,
        result: Option<(i64, i64)>,
    ) -> bool {
        &&& (result.is_none() <==> fresh && watermark.is_some() && watermark.unwrap() >= origin)
        &&& (result == Some((0, 0)) <==> !fresh)
        &&& (result.is_some() ==> {
            let deltas = result.unwrap();
            &&& (deltas.0 == 1 <==> fresh)
            &&& (deltas.0 == 0 || deltas.0 == 1)
            &&& (deltas.1 == 1 <==> fresh && descendants == Descendants::Invalidate)
            &&& (deltas.1 == 0 || deltas.1 == 1)
        })
    }

    pub open spec fn install_dispatch_rule(event: InstallEvent, result: InstallAction) -> bool {
        use InstallAction::*;
        &&& (result == Execute <==> event == InstallEvent::Admission(true))
        &&& (match event {
            InstallEvent::Absent => result == TryCreate,
            InstallEvent::Existing => result == Replay,
            InstallEvent::Admission(won) => {
                &&& (result == Execute <==> won)
                &&& (result == Replay <==> !won)
            }
            InstallEvent::Replay(phase, same) => {
                &&& (result == ModeConflict <==> phase == InstallPhase::Inherited)
                &&& (result == Mismatch <==> phase != InstallPhase::Inherited && !same)
                &&& (result == ReturnReceipt <==> same && phase == InstallPhase::Completed)
                &&& (result == ReturnFailure <==> same && phase == InstallPhase::Failed)
                &&& (result == InProgress <==> same && phase == InstallPhase::Started)
                &&& (result == Unknown <==> same && phase == InstallPhase::Indeterminate)
            }
            InstallEvent::Execution(outcome) => {
                &&& (result == WriteCompleted <==> outcome.is_ok())
                &&& (result == WriteFailed <==> outcome == Err(false))
                &&& (result == WriteIndeterminate <==> outcome == Err(true))
            }
        })
    }

    pub open spec fn install_record_rule(
        identity: bool, phase: InstallPhase, request: bool, receipt: bool, failure: bool, result: Option<InstallCorruption>,
    ) -> bool {
        &&& (result == Some(InstallCorruption::Identity) <==> !identity)
        &&& (result == Some(InstallCorruption::Inherited) <==> identity && phase == InstallPhase::Inherited && !receipt)
        &&& (result == Some(InstallCorruption::Request) <==> identity && !request && (phase == InstallPhase::Started || phase == InstallPhase::Indeterminate))
        &&& (result == Some(InstallCorruption::Receipt) <==> identity && phase == InstallPhase::Completed && !(request && receipt))
        &&& (result == Some(InstallCorruption::Failure) <==> identity && phase == InstallPhase::Failed && !(request && failure))
    }

    pub open spec fn command_limits_rule(timeout: u64, total: u64, output: u32, result: Option<LimitRefusal>) -> bool {
        let seconds = 1 <= timeout <= 600;
        let window = timeout <= total <= 1800;
        let bytes = 1 <= output <= 32768;
        &&& (result.is_none() <==> seconds && window && bytes)
        &&& (result == Some(LimitRefusal::Timeout) <==> !seconds)
        &&& (result == Some(LimitRefusal::Total) <==> seconds && !window)
        &&& (result == Some(LimitRefusal::Output) <==> seconds && window && !bytes)
    }

    pub open spec fn install_input_rule(length: usize, blank: bool, control: bool, digest: bool, result: InstallInput) -> bool {
        let identifier = length <= 256 && !blank && !control;
        &&& (result == InstallInput::CheckBounds <==> identifier && digest)
        &&& (result == InstallInput::Operation <==> !identifier)
        &&& (result == InstallInput::Digest <==> identifier && !digest)
    }

    pub open spec fn command_bytes_valid(command: Seq<u8>) -> bool {
        1 <= command.len() <= 16384
            && forall|i: int| 0 <= i < command.len() ==> #[trigger] command[i] != 0
    }

    pub open spec fn command_batch_rule(commands: Seq<&[u8]>, result: Option<CommandRefusal>) -> bool {
        &&& (result == Some(CommandRefusal::TooMany) <==> commands.len() > 64)
        &&& (result.is_none() <==> commands.len() <= 64
            && forall|i: int| 0 <= i < commands.len() ==> command_bytes_valid(#[trigger] commands[i]@))
        &&& (match result {
            Some(CommandRefusal::At(index)) => commands.len() <= 64 && index < commands.len()
                && !command_bytes_valid(commands[index as int]@)
                && (forall|i: int| 0 <= i < index ==> command_bytes_valid(#[trigger] commands[i]@)),
            _ => true,
        })
    }

    pub open spec fn journal_replay_rule(
        disk: JournalKey, input: JournalKey, projected_equal: bool, result: bool,
    ) -> bool {
        result <==> projected_equal && (match (disk, input) {
            (JournalKey::Mutation(a,b,c), JournalKey::Mutation(d,e,f)) => same_bytes(a@, d@) && same_bytes(b@, e@) && same_bytes(c@, f@),
            (JournalKey::Workspace(a,b,c,d,e), JournalKey::Workspace(f,g,h,i,j)) =>
                same_bytes(a@, f@) && same_bytes(b@, g@) && same_bytes(c@, h@) && same_bytes(d@, i@) && same_bytes(e@, j@),
            (JournalKey::Request(a,b,c), JournalKey::Request(d,e,f)) => same_bytes(a@, d@) && same_bytes(b@, e@) && same_bytes(c@, f@),
            _ => false,
        })
    }

    pub open spec fn worktree_identity_rule(digest: bool, operation: Seq<u8>, expected: Seq<u8>, result: bool) -> bool {
        result <==> digest && same_bytes(operation, expected) && expected.len() <= 256
    }

    pub open spec fn journal_shape_rule(status: JournalStatus, receipt: bool, failure: bool, result: JournalShape) -> bool {
        let published = status == JournalStatus::Completed;
        let pending = status == JournalStatus::Started;
        &&& (result == JournalShape::Valid <==> (pending || published) && !failure && receipt == published)
        &&& (result == JournalShape::MissingFailure <==> !(pending || published) && !receipt && !failure)
        &&& (result == JournalShape::ValidateFailure <==> status == JournalStatus::Failed && !receipt && failure)
        &&& (result == JournalShape::ValidateIndeterminate <==> status == JournalStatus::Indeterminate && !receipt && failure)
    }

    pub open spec fn journal_failure_rule(
        code: Seq<u8>, detail: &str, retryable: bool, expected: Option<&[u8]>, result: bool,
    ) -> bool {
        result <==> !retryable && 1 <= code.len() <= 128 && 1 <= detail@.len() <= 1024
            && (forall|i: int| 0 <= i < code.len() ==> crate::enforcement::failure_code_byte(#[trigger] code[i]))
            && !crate::enforcement::invalid_failure_detail(detail@, detail@.len() as int)
            && (expected.is_some() ==> same_bytes(code, expected.unwrap()@))
    }

    pub open spec fn workspace_id_byte(byte: u8) -> bool {
        b'a' <= byte <= b'z' || b'A' <= byte <= b'Z' || b'0' <= byte <= b'9' || byte == b'_'
    }

    pub open spec fn workspace_identity_rule(
        workspace: Seq<u8>, kind: Seq<u8>, operation: Seq<u8>, expected: Seq<u8>,
        credentials: Seq<u8>, digest: Seq<u8>, result: bool,
    ) -> bool {
        let alias = same_bytes(kind, b"setup"@) && same_bytes(operation, credentials);
        result <==> (same_bytes(operation, expected) || alias) && lowercase_hex(digest, 64)
            && 1 <= workspace.len() <= 128
            && forall|i: int| 0 <= i < workspace.len() ==> workspace_id_byte(#[trigger] workspace[i])
    }

    pub open spec fn journal_code_rule(op: JournalOperation, code: &str) -> bool {
        &&& (code@ == "agent_open_outcome_unknown"@ <==> op == JournalOperation::AgentOpen)
        &&& (code@ == "agent_close_outcome_unknown"@ <==> op == JournalOperation::AgentClose)
        &&& (code@ == "runtime_mutation_outcome_unknown"@ <==> op == JournalOperation::RuntimeMutation)
        &&& (code@ == "workspace_prepare_outcome_unknown"@ <==> op == JournalOperation::WorkspacePrepare)
        &&& (code@ == "workspace_setup_outcome_unknown"@ <==> op == JournalOperation::WorkspaceSetup)
        &&& (code@ == "workspace_remove_outcome_unknown"@ <==> op == JournalOperation::WorkspaceRemove)
    }

    pub open spec fn journal_subject_rule(
        structural: bool, left: Option<(&[u8], bool)>, right: Option<(&[u8], bool)>, result: bool,
    ) -> bool {
        let ordinary = left.is_none() && right.is_none();
        let digest_pair = left.is_some() && right.is_some() && left.unwrap().1 && right.unwrap().1
            && same_bytes(left.unwrap().0@, right.unwrap().0@);
        result <==> (ordinary && structural) || digest_pair
    }

    pub open spec fn journal_outcome_rule<T>(status: JournalStatus, ticket: T, result: JournalOutcome<T>) -> bool {
        &&& (result == JournalOutcome::Resume(ticket) <==> status == JournalStatus::Started)
        &&& (result == JournalOutcome::ReturnReceipt(ticket) <==> status == JournalStatus::Completed)
        &&& (result == JournalOutcome::ReturnFailure(ticket) <==> status == JournalStatus::Failed)
        &&& (result == JournalOutcome::ReturnIndeterminate(ticket) <==> status == JournalStatus::Indeterminate)
    }

    pub open spec fn workspace_operation_rule(kind: Seq<u8>, result: Option<JournalOperation>) -> bool {
        let prepare = same_bytes(kind, b"prepare"@);
        let setup = same_bytes(kind, b"setup"@);
        let remove = same_bytes(kind, b"remove"@);
        &&& (result == Some(JournalOperation::WorkspacePrepare) <==> prepare)
        &&& (result == Some(JournalOperation::WorkspaceSetup) <==> setup)
        &&& (result == Some(JournalOperation::WorkspaceRemove) <==> remove)
        &&& (result.is_none() <==> !(prepare || setup || remove))
    }

    pub open spec fn journal_owner_rule(disk: Seq<u8>, owner: Seq<u8>, path_valid: bool, result: bool) -> bool {
        result <==> path_valid && same_bytes(disk, owner)
    }

    pub open spec fn mutation_header_rule(operation: Seq<u8>, request: Seq<u8>, payload: Seq<u8>, result: bool) -> bool {
        result <==> operation.len() <= 256 && lowercase_hex(request, 64) && lowercase_hex(payload, 64)
    }

    pub open spec fn journal_binding_rule(
        version: u32, supported: u32, observed: Option<u64>, required: Option<u64>, result: Option<JournalMismatch>,
    ) -> bool {
        let generation_matches = observed == required;
        &&& (result.is_none() <==> version == supported && generation_matches)
        &&& (result == Some(JournalMismatch::Version) <==> version != supported)
        &&& (result == Some(JournalMismatch::Generation) <==> version == supported && !generation_matches)
    }

    pub open spec fn worktree_binding_rule(
        operation: Seq<u8>, expected: Seq<u8>, request: Seq<u8>, payload: Seq<u8>,
        workspace: bool, name: bool, base: Option<bool>, wire: bool, result: bool,
    ) -> bool {
        result <==> operation.len() <= 256 && same_bytes(operation, expected)
            && same_bytes(request, payload)
            && workspace && name && base != Some(false) && wire
    }

    pub open spec fn mutation_binding_rule(op: Seq<u8>, req: Seq<u8>, payload: Seq<u8>, evidence: AgentEvidence, result: bool) -> bool {
        result <==> (match evidence {
            AgentEvidence::Skill(id, digest, valid) =>
                same_bytes(op,id@) && same_bytes(req,digest@) && valid && same_bytes(payload,req),
            AgentEvidence::Create(safe, id) => safe && same_bytes(op,id@),
            AgentEvidence::Open(safe, instance, home, cwd) => safe && instance && home && cwd,
            AgentEvidence::Close(safe, instance, wire) => safe && instance && wire && same_bytes(payload,req),
            AgentEvidence::Remove(safe, id, wire) => safe && wire && same_bytes(op,id@) && same_bytes(payload,req),
        })
    }

    pub open spec fn receipt_binding_rule(
        actual: (&[u8], &[u8], &[u8]), expected: (&[u8], &[u8], &[u8]),
        evidence: ReceiptEvidence, result: bool,
    ) -> bool {
        result <==> same_bytes(actual.0@, expected.0@)
            && same_bytes(actual.1@, expected.1@)
            && same_bytes(actual.2@, expected.2@)
            && (match evidence {
                ReceiptEvidence::TargetOnly => true,
                ReceiptEvidence::AgentHome(path) => path,
                ReceiptEvidence::AgentOpen { cwd, home, conversation } =>
                    same_bytes(cwd.0@,cwd.1@) && same_bytes(home.0@,home.1@) && conversation.is_none(),
                ReceiptEvidence::Skill { skill, archive } =>
                    same_bytes(skill.0@,skill.1@) && same_bytes(archive.0@,archive.1@),
                ReceiptEvidence::WorktreeRemove(name, requested) => same_bytes(name@,requested@),
                ReceiptEvidence::WorktreeAdd { name, branch, path_matches, base } =>
                    same_bytes(name.0@,name.1@) && same_bytes(branch.0@,branch.1@) && path_matches
                        && (lowercase_hex(base@,40) || lowercase_hex(base@,64)),
            })
    }

    pub open spec fn workspace_receipt_rule(
        actual: (&[u8], &[u8], &[u8]), expected: (&[u8], &[u8], &[u8]), names: (&[u8], &[u8]),
        path: bool, resolved: Seq<u8>, source: SourceCommit, reported: Option<&[u8]>, result: bool,
    ) -> bool {
        result <==> same_bytes(actual.0@,expected.0@) && same_bytes(actual.1@,expected.1@)
            && same_bytes(actual.2@,expected.2@) && same_bytes(names.0@,names.1@) && path
            && (lowercase_hex(resolved,40) || lowercase_hex(resolved,64))
            && (match source {
                SourceCommit::Absent => reported.is_none(),
                SourceCommit::Snapshot => reported.is_some() && (lowercase_hex(reported.unwrap()@,40) || lowercase_hex(reported.unwrap()@,64)),
                SourceCommit::Public(commit) => reported.is_some() && same_bytes(reported.unwrap()@,commit@),
            })
    }

    pub open spec fn setup_receipts_rule(
        actual: (&[u8], &[u8], &[u8]), expected: (&[u8], &[u8], &[u8]), count: usize,
        commands: Seq<SetupCommand>, result: bool,
    ) -> bool {
        result <==> same_bytes(actual.0@, expected.0@) && same_bytes(actual.1@, expected.1@)
            && same_bytes(actual.2@, expected.2@) && commands.len() == count
            && (forall|i:int| 0 <= i < commands.len() ==> {
                let row = #[trigger] commands[i];
                &&& row.index as int == if i > u32::MAX { u32::MAX as int } else { i }
                &&& row.exit_code == 0
                &&& lowercase_hex(row.stdout@,64)
                &&& lowercase_hex(row.stderr@,64)
            })
    }
}
