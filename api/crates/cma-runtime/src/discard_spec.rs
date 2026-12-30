use crate::enforcement::same_bytes;
use vstd::prelude::*;

verus! {

    pub open spec fn staging_key_rule(saved: (&[u8], &[u8]), expected: (&[u8], &[u8]), result: bool) -> bool {
        result <==> same_bytes(saved.0@, expected.0@)
            && same_bytes(saved.1@, expected.1@)
    }

    pub open spec fn legacy_isolation_rule(
        state: DiscardState, inode: (u64,u64), size: usize, admitted: (&[u8],&[u8]),
        intent: (&[u8],&[u8]), marker: (&[u8],&[u8]), source: Option<(&[u8],&[u8])>, result: bool,
    ) -> bool {
        result <==> size == 32 && state == DiscardState::Isolated(inode)
            && same_bytes(intent.0@, admitted.0@) && same_bytes(intent.1@, admitted.1@)
            && same_bytes(marker.0@, admitted.0@) && same_bytes(marker.1@, admitted.1@)
            && (source.is_none() || same_bytes(source.unwrap().0@, source.unwrap().1@))
    }

    pub open spec fn discard_join_rule(state: DiscardState, checkpoint: Option<StageObservation>, present: bool,
        started: bool, tracks: bool, empty: bool, result: JoinDecision) -> bool {
        let unmarked = state == DiscardState::Unmarked && !started;
        let waiting = state is Pending || state is Isolated || state == DiscardState::Absent;
        let no_writer = (waiting && !present) || (unmarked && checkpoint.is_none() && (tracks || empty));
        let clone = unmarked && checkpoint.is_some() && checkpoint.unwrap().cloned && !checkpoint.unwrap().setup_running;
        let legacy = state == DiscardState::Legacy && !present && checkpoint.is_some();
        &&& (result == JoinDecision::NoWriter <==> no_writer)
        &&& (result == JoinDecision::RequireJoin <==> !no_writer && !clone && !legacy && !(state is Pending && present))
        &&& (forall|id:(u64,u64)| result == JoinDecision::VerifyCheckout(id) <==>
            (state == DiscardState::Pending(id) && present) || (clone && id == checkpoint.unwrap().identity))
        &&& (forall|id:(u64,u64)| result == JoinDecision::VerifyLegacyTrash(id) <==>
            legacy && id == checkpoint.unwrap().identity)
    }

    pub open spec fn discard_plan_rule(state: DiscardState, present: bool, checkpoint: Option<(u64,u64)>, result: DiscardPlan) -> bool {
        let terminal = state is Isolated || state == DiscardState::Absent;
        &&& (result == DiscardPlan::Reappeared <==> present && terminal)
        &&& (result == DiscardPlan::Complete <==> !present && state == DiscardState::Absent)
        &&& (result == DiscardPlan::Start <==> present && !terminal && !(state is Pending) && (state != DiscardState::Legacy || checkpoint.is_some()))
        &&& (result == DiscardPlan::MissingIdentity <==> state == DiscardState::Legacy && checkpoint.is_none())
        &&& (result == DiscardPlan::MissingEvidence <==> !present && state == DiscardState::Unmarked && checkpoint.is_some())
        &&& (result == DiscardPlan::MarkAbsent <==> !present && state == DiscardState::Unmarked && checkpoint.is_none())
        &&& (forall|id:(u64,u64)| result == DiscardPlan::Release(id) <==> !present && state == DiscardState::Isolated(id))
        &&& (forall|id:(u64,u64)| result == DiscardPlan::Resume(id) <==> state == DiscardState::Pending(id))
        &&& (forall|id:(u64,u64)| result == DiscardPlan::VerifyLegacy(id) <==> !present && state == DiscardState::Legacy && checkpoint == Some(id))
    }

    pub open spec fn discard_preflight_rule(state: DiscardState, checkpoint: Option<(u64,u64)>, started: Option<bool>, tracking: bool, empty: bool, result: Preparation) -> bool {
        let stored = match state {
            DiscardState::Pending(id) => Some(id),
            DiscardState::Isolated(id) => Some(id),
            _ => None,
        };
        let conflict = stored.is_some() && checkpoint.is_some() && stored != checkpoint;
        let fresh = state == DiscardState::Unmarked && checkpoint.is_none();
        let clear = fresh && started == Some(false) && (tracking || empty);
        &&& (result == Preparation::IdentityConflict <==> conflict)
        &&& (result == Preparation::ReadSetupMarker <==> fresh && started.is_none())
        &&& (result == Preparation::ClearUnrecorded <==> clear)
        &&& (forall|id:Option<(u64,u64)>| result == Preparation::Verify(id) <==>
            !conflict && !clear && !(fresh && started.is_none()) && id == if stored.is_some() { stored } else { checkpoint })
    }

    pub open spec fn discard_absence_rule(state:DiscardState, checkpoint:bool, present:bool, started:Option<bool>, result:Absence) -> bool {
        let unknown = state == DiscardState::Unmarked || state == DiscardState::Absent;
        let contradiction = state == DiscardState::Absent && checkpoint;
        &&& (result == Absence::Conflict <==> !present && (contradiction || (unknown && started == Some(true))))
        &&& (result == Absence::ReadSetupMarker <==> !present && !contradiction && unknown && started.is_none())
        &&& (result == Absence::Consistent <==> present || (!contradiction && (!unknown || started == Some(false))))
    }

    pub open spec fn writer_file_rule(kind: WriterFile, regular: bool, size: u64, result: bool) -> bool {
        result <==> regular && (size == 0 || (kind is Record && 1 <= size <= 4096))
    }

    pub open spec fn writer_claim_rule(saved:Option<RemovalWriter>, next:RemovalWriter, result:bool) -> bool {
        result <==> saved.is_none() || (same_bytes(saved.unwrap().sandbox@, next.sandbox@)
            && same_bytes(saved.unwrap().home@, next.home@)
            && next.generation >= saved.unwrap().generation)
    }

    pub open spec fn writer_guard_rule(saved:Option<RemovalWriter>, current:RemovalWriter,result:bool) -> bool {
        result <==> saved.is_some() && same_bytes(saved.unwrap().sandbox@,current.sandbox@)
            && same_bytes(saved.unwrap().home@,current.home@)
            && saved.unwrap().generation == current.generation
            && same_bytes(saved.unwrap().boot@,current.boot@)
    }

    pub open spec fn slot_binding_rule(saved:(&[u8],&[u8]), request:(&[u8],&[u8]), result:Option<bool>) -> bool {
        let owns = same_bytes(saved.0@, request.0@);
        let directory = same_bytes(saved.1@, request.1@);
        &&& (result.is_none() <==> owns && !directory)
        &&& (result == Some(true) <==> owns && directory)
        &&& (result == Some(false) <==> !owns)
    }

    pub open spec fn removal_scope_rule(successor:bool,started:bool,result:Option<RemovalScope>) -> bool {
        let first_on_successor = successor && !started;
        &&& (result == Some(RemovalScope::CheckLiveName) <==> !successor)
        &&& (result == Some(RemovalScope::ReplayPredecessor) <==> successor && !first_on_successor)
        &&& (result.is_none() <==> first_on_successor)
    }

    pub open spec fn visible_child_rule(binding: Option<bool>, inside:bool, requested:bool, scope:RemovalScope, result:bool) -> bool {
        result <==> ((requested && inside && binding == Some(true))
            || (!requested && !inside && binding != Some(true))
            || (!requested && inside && binding == Some(false) && scope == RemovalScope::ReplayPredecessor))
    }

    pub open spec fn inventory_row_valid(row: InventoryRow) -> bool {
        &&& (row.binding == Some(true) ==> row.requested)
        &&& (row.binding == Some(false) ==> !row.requested)
        &&& (row.requested ==> row.binding == Some(true) || row.absent)
    }

    pub open spec fn inventory_complete_rule(rows:Seq<InventoryRow>, result:bool) -> bool {
        result <==> forall|i:int| 0 <= i < rows.len() ==> inventory_row_valid(#[trigger] rows[i])
    }

    pub open spec fn removal_inventory_rule(input:usize, pending:usize, pairs:Seq<(&[u8],&[u8])>, result:bool) -> bool {
        result <==> pairs.len() == input && pairs.len() == pending
            && (forall|i:int| 0 <= i < pairs.len() ==> same_bytes(#[trigger] pairs[i].0@,pairs[i].1@))
    }

    pub open spec fn stop_evidence_rule(expected:(&[u8],&[u8]),outstanding:bool,stopped:Option<(&[u8],&[u8],u32)>,result:bool) -> bool {
        result <==> outstanding && (stopped.is_none() || (
            same_bytes(stopped.unwrap().0@,expected.0@) && same_bytes(stopped.unwrap().1@,expected.1@)
            && stopped.unwrap().2 == 0))
    }

    pub open spec fn children_joined_rule(outstanding: usize,result:bool) -> bool {
        !result <==> outstanding > 0
    }

    pub open spec fn trash_identity_rule(expected:(u64,u64), directory:bool, observed:(u64,u64),result:bool) -> bool {
        result <==> directory && observed == expected
    }

    pub open spec fn session_root_rule(pid: i32, saved: u64, start: u64, session: i32, group: i32, state: char, result: bool) -> bool {
        result <==> !(start != saved || pid != group || pid != session || state == 'X' || state == 'Z')
    }

    pub open spec fn session_member_rule(start: u64, root: Option<u64>, result: bool) -> bool {
        result <==> root.is_some() && !(start < root.unwrap())
    }

    pub open spec fn writer_descendant_rule(pid: i32, start: u64, parent: Option<u64>, session: Option<u64>, result: bool) -> bool {
        result <==> pid >= 2 && ((parent.is_some() && parent.unwrap() <= start) || (session.is_some() && session.unwrap() <= start))
    }

    pub open spec fn setup_exempt_rule(state: char, current: (i32, u64), ancestor: Option<i32>, sibling: Option<i32>, snapshot: Option<(i32, u64)>, result: bool) -> bool {
        result <==> state == 'Z' || state == 'X' || ancestor == Some(current.0) || sibling == Some(current.0)
            || (snapshot.is_some() && snapshot.unwrap().0 == current.0 && snapshot.unwrap().1 == current.1)
    }

    pub open spec fn checkout_site_rule(index: usize, observed: &[u8], expected: &[u8], result: Option<bool>) -> bool {
        &&& (result == Some(true) <==> same_bytes(observed@, expected@))
        &&& (result == Some(false) <==> index == 0 && !same_bytes(observed@, expected@))
        &&& (result.is_none() <==> index != 0 && !same_bytes(observed@, expected@))
    }

    pub open spec fn isolation_source_rule(historical: bool, source: Option<&[&[u8]]>, name: &[u8], workspace_id: &[u8], result: bool) -> bool {
        result <==> (source.is_none() && !historical) || (source.is_some() && {
            let path = source.unwrap()@;
            let published = path.len() == 1 && same_bytes(path[0]@, name@);
            let private = historical && path.len() == 3
                && same_bytes(path[0]@, b".cma"@)
                && (same_bytes(path[1]@, b"preparing"@) || same_bytes(path[1]@, b"removing"@))
                && same_bytes(path[2]@, workspace_id@);
            published || private
        })
    }

    pub open spec fn isolation_key_rule(saved: (&[u8], &[u8], &[u8]), requested: (&[u8], &[u8], &[u8]), result: bool) -> bool {
        result <==> same_bytes(saved.0@, requested.0@) && same_bytes(saved.1@, requested.1@) && same_bytes(saved.2@, requested.2@)
    }

    pub open spec fn marker_shape_rule(regular: bool, size: u64, result: bool) -> bool {
        result <==> !(size > 64 || !regular)
    }

    pub open spec fn trash_digest_rule(expected: &[u8], actual: &[u8], result: bool) -> bool {
        result <==> actual@.len() == 64 && same_bytes(expected@, actual@)
    }
}
