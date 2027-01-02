verus! {

use crate::writer::lexically_before;
use vstd::utf8::encode_utf8;

pub open spec fn workspace_ordinary_proposal_result(schedule:WorkSchedule<'_>,revision:u64,next_fence:u64,holder:String,now:&str,expiry:String,result:Result<WorkspaceOrdinaryProposal,WorkspaceOrdinaryProposalError>) -> bool {
    let due = (schedule.status is Preparing || schedule.status is Removing)
        && !lexically_before(encode_utf8(now@),encode_utf8(schedule.ready_at@))
        && (schedule.lease_until is None || (schedule.lease_until matches Some(until)
            && !lexically_before(encode_utf8(now@),encode_utf8(until@))));
    let nonblank = exists|index:int| 0 <= index < holder@.len() && !(#[trigger] holder@[index]).is_whitespace();
    let valid = nonblank && lexically_before(encode_utf8(now@),encode_utf8(expiry@));
    let invalid = !valid;
    let exhausted = valid && next_fence == u64::MAX;
    &&& (result == Err(WorkspaceOrdinaryProposalError::InvalidLease) <==> !due || (due && invalid))
    &&& (result == Err(WorkspaceOrdinaryProposalError::FenceExhausted) <==> due && exhausted)
    &&& (result == Err(WorkspaceOrdinaryProposalError::RevisionExhausted) <==> due && !invalid && !exhausted && revision == u64::MAX)
    &&& (result is Ok <==> due && !invalid && !exhausted && revision < u64::MAX)
    &&& (result matches Ok(plan) ==> plan.revision as int == revision as int + 1 && plan.fence == next_fence
        && plan.next_fence as int == next_fence as int + 1 && plan.holder@ == holder@ && plan.expiry@ == expiry@)
}

pub open spec fn workspace_numbered_row_result<T,E>(observed:Result<Option<T>,E>, result:Result<T,WorkspaceNumberedReadError<E>>) -> bool {
    &&& (result is Ok <==> observed matches Ok(Some(_)))
    &&& (result matches Ok(row) ==> observed == Ok(Some(row)))
    &&& (result == Err(WorkspaceNumberedReadError::Missing) <==> observed == Ok(None))
    &&& (result matches Err(WorkspaceNumberedReadError::Driver(_)) <==> observed is Err)
    &&& (result matches Err(WorkspaceNumberedReadError::Driver(error)) ==> observed == Err(error))
}

pub open spec fn workspace_numbered_clock_result<E>(status:WorkspaceStatus,observed:Result<i64,E>,result:Result<WorkspaceNumberedRoute,E>) -> bool {
    &&& (result is Ok <==> observed is Ok)
    &&& (result matches Err(error) ==> observed == Err(error))
    &&& (result matches Ok(WorkspaceNumberedRoute::Creation(_)) <==> status is Preparing && observed is Ok)
    &&& (result matches Ok(WorkspaceNumberedRoute::Removal(_)) <==> !(status is Preparing) && observed is Ok)
    &&& (result matches Ok(WorkspaceNumberedRoute::Creation(now)) ==> observed == Ok(now))
    &&& (result matches Ok(WorkspaceNumberedRoute::Removal(now)) ==> observed == Ok(now))
}

}
