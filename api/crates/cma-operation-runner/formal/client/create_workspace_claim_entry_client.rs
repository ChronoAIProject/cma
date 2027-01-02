use cma_operation_runner::{fenced_timeout::create_workspace_claim_entry::*,writer::WorkSchedule};
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;

verus! {

pub fn check_workspace_ordinary_proposal() {
    let good=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"a",lease_until:Some("b")},7,9,"member".to_owned(),"b","c".to_owned());
    let not_due=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"c",lease_until:None},u64::MAX,u64::MAX,"member".to_owned(),"b","c".to_owned());
    let equal_expiry=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"a",lease_until:None},u64::MAX,u64::MAX,"member".to_owned(),"b","b".to_owned());
    let no_holder=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"a",lease_until:None},u64::MAX,u64::MAX,"".to_owned(),"b","c".to_owned());
    let fence=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"a",lease_until:None},u64::MAX,u64::MAX,"member".to_owned(),"b","c".to_owned());
    let revision=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"a",lease_until:None},u64::MAX,9,"member".to_owned(),"b","c".to_owned());
    let held=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"a",lease_until:Some("c")},7,9,"member".to_owned(),"b","c".to_owned());
    let removal=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Removing,ready_at:"a",lease_until:None},7,9,"member".to_owned(),"b","c".to_owned());
    let already_ready=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Ready,ready_at:"a",lease_until:None},7,9,"member".to_owned(),"b","c".to_owned());
    let blank=workspace_ordinary_proposal(WorkSchedule {status:WorkspaceStatus::Preparing,ready_at:"a",lease_until:None},7,9," ".to_owned(),"b","c".to_owned());
    proof {reveal_strlit(" ");reveal_strlit("a");reveal_strlit("b");reveal_strlit("c");reveal_strlit("member");reveal_strlit("");}
    assert((good is Ok && good->Ok_0.revision == 8 && good->Ok_0.next_fence == 10 && good->Ok_0.fence == 9 && good->Ok_0.holder@ == "member"@ && good->Ok_0.expiry@ == "c"@) && not_due == Err(WorkspaceOrdinaryProposalError::InvalidLease) && equal_expiry == Err(WorkspaceOrdinaryProposalError::InvalidLease) && no_holder == Err(WorkspaceOrdinaryProposalError::InvalidLease) && fence == Err(WorkspaceOrdinaryProposalError::FenceExhausted) && revision == Err(WorkspaceOrdinaryProposalError::RevisionExhausted) && held == Err(WorkspaceOrdinaryProposalError::InvalidLease) && removal is Ok && already_ready == Err(WorkspaceOrdinaryProposalError::InvalidLease) && blank == Err(WorkspaceOrdinaryProposalError::InvalidLease)); // checks workspace_ordinary_proposal_result with create_workspace_claim_entry_client::check_workspace_ordinary_proposal in create_workspace_claim_entry::ordinary_proposal_keeps_custody_and_error_priority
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
