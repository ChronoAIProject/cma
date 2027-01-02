use super::{delete_predecessor_result, delete_purge_result};

verus! {

pub open spec fn delete_terminal_read_result(read: DeleteTerminalRead<'_>, action: DeleteTerminalAction) -> bool {
    match read {
        DeleteTerminalRead::BeforeSnapshot { kind, phase, at, fence } => {
            let valid = kind is DeleteAgent && phase is Executing && at is Some;
            &&& (!valid ==> action is Conflict)
            &&& (valid && fence is None ==> action is ReadFence)
            &&& (valid && (fence matches Some(DeleteTerminalFence::Current)) ==> action is ReadSnapshot)
            &&& (valid && (fence matches Some(DeleteTerminalFence::Superseded)) ==> action is Superseded)
            &&& (valid && (fence matches Some(DeleteTerminalFence::StaleFence)) ==> action is StaleFence)
        },
        DeleteTerminalRead::Predecessor { revision, expected_revision, status, has_turn, has_stop, agent, worktree_agent } => {
            &&& (action is PrepareGuard || action is Superseded)
            &&& delete_predecessor_result(revision, expected_revision, status, has_turn, has_stop, agent, worktree_agent, action is PrepareGuard)
        },
        DeleteTerminalRead::Purged { authority, request, receipt } => {
            &&& (action is EncodeFinality || action is Conflict)
            &&& delete_purge_result(authority, request, receipt, action is EncodeFinality)
        },
        DeleteTerminalRead::Undispatched { qualified } => {
            &&& (action is EncodeFinality <==> qualified)
            &&& (action is EncodeFinality || action is Superseded)
        },
        DeleteTerminalRead::Offline { parent, has_runtime } => {
            &&& (action is EncodeFinality <==> parent is Paused && !has_runtime)
            &&& (action is EncodeFinality || action is Superseded)
        },
        DeleteTerminalRead::GuardedRow { found } => {
            &&& (action is BuildFrame <==> found)
            &&& (action is BuildFrame || action is Superseded)
        },
    }
}

}
