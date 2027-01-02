use cma_operation_runner::{fenced_timeout::create_workspace_claim_creation::*,writer::ClaimRequest};
use cma_sandbox_domain::{lease::{ActiveOpLease,lease_facts},status::WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn check_workspace_mongo_creation_read() {
    let input=WorkspaceCreationProbe {workspace:"workspace",status:WorkspaceStatus::Preparing,resolved_commit_present:false,recovery_present:false,attempts:0,staged_work_fence:1,binding_present:false,binding_projection:None};
    let first=workspace_mongo_creation_read::<u64>(input,None);
    let unbound=workspace_mongo_creation_read(input,Some(7u64));
    let bound=workspace_mongo_creation_read(WorkspaceCreationProbe {binding_present:true,binding_projection:Some(true),..input},Some(7u64));
    let missing=workspace_mongo_creation_read(WorkspaceCreationProbe {binding_present:true,..input},Some(7u64));
    let negative=workspace_mongo_creation_read(WorkspaceCreationProbe {binding_present:true,binding_projection:Some(false),..input},Some(7u64));
    let bound_absent=workspace_mongo_creation_read::<u64>(WorkspaceCreationProbe {binding_present:true,binding_projection:Some(true),..input},None);
    let repeated=workspace_mongo_creation_read::<u64>(WorkspaceCreationProbe {attempts:1,..input},None);
    let recovered=workspace_mongo_creation_read::<u64>(WorkspaceCreationProbe {recovery_present:true,..input},None);
    let committed=workspace_mongo_creation_read::<u64>(WorkspaceCreationProbe {resolved_commit_present:true,..input},None);
    let late=workspace_mongo_creation_read::<u64>(WorkspaceCreationProbe {staged_work_fence:2,..input},None);
    let wrong_kind=workspace_mongo_creation_read::<u64>(WorkspaceCreationProbe {status:WorkspaceStatus::Removing,..input},None);
    proof {reveal_strlit("workspace:");reveal_strlit("workspace");reveal_strlit(":create");reveal_strlit("workspace:workspace:create"); assert("workspace:"@ + "workspace"@ + ":create"@ =~= "workspace:workspace:create"@);}
    let ghost first_identity = match &first { WorkspaceCreationRead::Start(operation) => operation@ == "workspace:workspace:create"@, _ => false };
    assert(first_identity); // checks workspace_mongo_creation_read_result with create_workspace_claim_creation_client::check_workspace_mongo_creation_read in create_workspace_claim_creation::mongo_creation_reads_only_the_exact_allowed_incumbent
    assert(unbound matches WorkspaceCreationRead::Decode {raw:7,binding_matches:None});
    assert(bound matches WorkspaceCreationRead::Decode {raw:7,binding_matches:Some(true)});
    assert(missing is Decline);
    assert(negative is Decline);
    assert(bound_absent is Decline);
    assert(repeated is Decline);
    assert(recovered is Decline);
    assert(committed is Decline);
    assert(late is Decline);
    assert(wrong_kind is Decline);
}

pub fn check_workspace_mongo_creation(
    live:ActiveOpLease, expired:ActiveOpLease, transferred:ActiveOpLease,
    canonical:ActiveOpLease, explicit_origin:ActiveOpLease, wrong_kind:ActiveOpLease,
    overflow:ActiveOpLease,
)
    requires
        lease_facts(&live).5 > 1000,
        lease_facts(&expired).1 is CreateWorkspace, lease_facts(&expired).4 == "member"@,
        lease_facts(&expired).2 < i64::MAX, lease_facts(&expired).5 <= i64::MAX - 5000,
        lease_facts(&transferred).1 is CreateWorkspace, lease_facts(&transferred).4 == "member"@,
        lease_facts(&transferred).2 < i64::MAX, lease_facts(&transferred).5 <= i64::MAX - 5000,
        lease_facts(&canonical).1 is CreateWorkspace, lease_facts(&canonical).4 == "workspace-admission"@,
        lease_facts(&canonical).7 is Executing, lease_facts(&canonical).6 as int == lease_facts(&canonical).5 as int + 180_000,
        lease_facts(&canonical).2 < i64::MAX, lease_facts(&canonical).5 <= i64::MAX - 5000,
        lease_facts(&explicit_origin).1 is CreateWorkspace,
        lease_facts(&wrong_kind).1 is RemoveWorkspace,
        lease_facts(&overflow).1 is CreateWorkspace, lease_facts(&overflow).4 == "member"@,
        lease_facts(&overflow).2 == i64::MAX, lease_facts(&overflow).5 <= i64::MAX - 5000,
{
    let first=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::First {operation_id:"workspace:w:create".to_owned()},ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let corrupt=workspace_mongo_creation(WorkspaceMongoCreation::Incumbent {decoded:Err(31u64),binding_matches:Some(true),origin_key_present:false},ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let declined=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::Incumbent {decoded:Ok(live),binding_matches:Some(true),origin_key_present:false},ClaimRequest {holder:"member".to_owned(),now_ms:1000});
    let ghost old = lease_facts(&expired);
    let now=expired.observe().until_ms;
    let renewed=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::Incumbent {decoded:Ok(expired),binding_matches:Some(true),origin_key_present:false},ClaimRequest {holder:"member".to_owned(),now_ms:now});
    let ghost before = lease_facts(&transferred);
    let now=transferred.observe().until_ms;
    let takeover=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::Incumbent {decoded:Ok(transferred),binding_matches:Some(true),origin_key_present:false},ClaimRequest {holder:"other".to_owned(),now_ms:now});
    let ghost admitted = lease_facts(&canonical);
    let now=canonical.observe().until_ms;
    let admitted_claim=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::Incumbent {decoded:Ok(canonical),binding_matches:None,origin_key_present:false},ClaimRequest {holder:"member".to_owned(),now_ms:now});
    let now=explicit_origin.observe().until_ms;
    let origin_refused=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::Incumbent {decoded:Ok(explicit_origin),binding_matches:None,origin_key_present:true},ClaimRequest {holder:"member".to_owned(),now_ms:now});
    let now=wrong_kind.observe().until_ms;
    let kind_refused=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::Incumbent {decoded:Ok(wrong_kind),binding_matches:Some(true),origin_key_present:false},ClaimRequest {holder:"member".to_owned(),now_ms:now});
    let now=overflow.observe().until_ms;
    let exhausted=workspace_mongo_creation::<u64>(WorkspaceMongoCreation::Incumbent {decoded:Ok(overflow),binding_matches:Some(true),origin_key_present:false},ClaimRequest {holder:"member".to_owned(),now_ms:now});
    proof { reveal_strlit("workspace:w:create"); reveal_strlit("workspace-admission"); reveal_strlit("member"); reveal_strlit("other"); }
    let ghost first_exact = first is Ok && first->Ok_0 is Some && {
        let facts=lease_facts(&first->Ok_0->Some_0);
        facts.0 == "workspace:w:create"@ && facts.1 is CreateWorkspace && facts.2 == 1 && facts.3 is None
            && facts.4 == "member"@ && facts.5 == 6000 && facts.6 == 181000 && facts.7 is Executing
    };
    let ghost same_exact = renewed is Ok && renewed->Ok_0 is Some && {
        let facts=lease_facts(&renewed->Ok_0->Some_0);
        (facts.0,facts.1,facts.4,facts.6,facts.7)==(old.0,old.1,old.4,old.6,old.7)
            && facts.2 as int == old.2 as int+1 && facts.5 as int == old.5 as int+5000
            && (facts.3 matches Some(origin) && origin == old.3.unwrap_or(old.2))
    };
    let ghost transfer_exact = takeover is Ok && takeover->Ok_0 is Some && {
        let facts=lease_facts(&takeover->Ok_0->Some_0);
        (facts.0,facts.1,facts.6,facts.7)==(before.0,before.1,before.6,before.7)
            && facts.4 == "other"@ && facts.2 as int == before.2 as int+1 && facts.5 as int == before.5 as int+5000
            && (facts.3 matches Some(origin) && origin == before.3.unwrap_or(before.2))
    };
    let ghost admitted_exact = admitted_claim is Ok && admitted_claim->Ok_0 is Some && {
        let facts=lease_facts(&admitted_claim->Ok_0->Some_0);
        facts.0 == admitted.0 && facts.4 == "member"@ && facts.6 == admitted.6 && facts.2 as int == admitted.2 as int+1
    };
    assert(first_exact && corrupt == Err(WorkspaceCreationFailure::Decode(31)) && declined == Ok(None) && same_exact && transfer_exact && admitted_exact && origin_refused == Ok(None) && kind_refused == Ok(None) && exhausted == Err(WorkspaceCreationFailure::Conflict)); // checks workspace_mongo_creation_result with create_workspace_claim_creation_client::check_workspace_mongo_creation in create_workspace_claim_creation::mongo_creation_preserves_corruption_and_exact_created_lease
}

}
