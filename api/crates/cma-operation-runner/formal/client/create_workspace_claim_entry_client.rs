use cma_operation_runner::{fenced_timeout::create_workspace_claim_entry::*,writer::{WorkSchedule,lexically_before}};
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_workspace_ordinary_proposal(holder:&str, blank_holder:&str, a:&str, b:&str, c:&str)
    requires
        exists|i:int| 0 <= i < holder@.len() && !(#[trigger] holder@[i]).is_whitespace(),
        forall|i:int| 0 <= i < blank_holder@.len() ==> (#[trigger] blank_holder@[i]).is_whitespace(),
        encode_utf8(a@) == seq![97u8], encode_utf8(b@) == seq![98u8], encode_utf8(c@) == seq![99u8],
{
    proof {
        reveal_strlit("");
        assert(lexically_before(seq![98u8],seq![99u8])) by { assert(seq![98u8][0] < seq![99u8][0]); }
        assert(!lexically_before(seq![98u8],seq![97u8]));
        assert(!lexically_before(seq![98u8],seq![98u8]));
    }
    let good=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:a,lease_until:Some(b)},7,9,holder.to_owned(),b,c.to_owned());
    let not_due=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:c,lease_until:None},u64::MAX,u64::MAX,holder.to_owned(),b,c.to_owned());
    let equal_expiry=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:a,lease_until:None},u64::MAX,u64::MAX,holder.to_owned(),b,b.to_owned());
    let no_holder=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:a,lease_until:None},u64::MAX,u64::MAX,"".to_owned(),b,c.to_owned());
    let fence=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:a,lease_until:None},u64::MAX,u64::MAX,holder.to_owned(),b,c.to_owned());
    let revision=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:a,lease_until:None},u64::MAX,9,holder.to_owned(),b,c.to_owned());
    let held=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:a,lease_until:Some(c)},7,9,holder.to_owned(),b,c.to_owned());
    let removal=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Removing,ready_at:a,lease_until:None},7,9,holder.to_owned(),b,c.to_owned());
    let already_ready=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Ready,ready_at:a,lease_until:None},7,9,holder.to_owned(),b,c.to_owned());
    let blank=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:a,lease_until:None},7,9,blank_holder.to_owned(),b,c.to_owned());
    assert(good is Ok);
    assert(good->Ok_0.revision == 8);
    assert(good->Ok_0.next_fence == 10);
    assert(good->Ok_0.fence == 9);
    assert(good->Ok_0.holder@ == holder@);
    assert(good->Ok_0.expiry@ == c@); // checks workspace_ordinary_proposal_result with create_workspace_claim_entry_client::check_workspace_ordinary_proposal in create_workspace_claim_entry::ordinary_proposal_keeps_custody_and_error_priority
    assert(not_due == Err(WorkspaceOrdinaryProposalError::InvalidLease));
    assert(equal_expiry == Err(WorkspaceOrdinaryProposalError::InvalidLease));
    assert(no_holder == Err(WorkspaceOrdinaryProposalError::InvalidLease));
    assert(fence == Err(WorkspaceOrdinaryProposalError::FenceExhausted));
    assert(revision == Err(WorkspaceOrdinaryProposalError::RevisionExhausted));
    assert(held == Err(WorkspaceOrdinaryProposalError::InvalidLease));
    assert(removal is Ok);
    assert(already_ready == Err(WorkspaceOrdinaryProposalError::InvalidLease));
    assert(blank == Err(WorkspaceOrdinaryProposalError::InvalidLease));
}

pub fn check_workspace_numbered_row() {
    let found=workspace_numbered_row::<u64,u64>(Ok(Some(7)));
    let absent=workspace_numbered_row::<u64,u64>(Ok(None));
    let error=workspace_numbered_row::<u64,u64>(Err(19));
    assert(found == Ok(7) && absent == Err(WorkspaceNumberedReadError::Missing) && error == Err(WorkspaceNumberedReadError::Driver(19))); // checks workspace_numbered_row_result with create_workspace_claim_entry_client::check_workspace_numbered_row in create_workspace_claim_entry::numbered_row_preserves_read_refusal_and_exact_row
}

pub fn check_workspace_numbered_clock() {
    let create=workspace_numbered_clock::<u64>(WorkspaceStatus::Preparing,Ok(101));
    let remove=workspace_numbered_clock::<u64>(WorkspaceStatus::Removing,Ok(103));
    let error=workspace_numbered_clock::<u64>(WorkspaceStatus::Preparing,Err(19));
    assert((create matches Ok(WorkspaceNumberedRoute::Creation(101))) && (remove matches Ok(WorkspaceNumberedRoute::Removal(103))) && error == Err(19)); // checks workspace_numbered_clock_result with create_workspace_claim_entry_client::check_workspace_numbered_clock in create_workspace_claim_entry::server_clock_refusal_precedes_the_lease_route
}

}
