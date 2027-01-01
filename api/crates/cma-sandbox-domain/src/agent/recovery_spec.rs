use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn kept_recovery_rule(
    owner: WorktreeOwner<'_>, now: RecoveryCounters, then: RecoveryCounters, failed: FailedWorktree<'_>,
    evidence: RecoveryEvidence<'_>, kept: bool,
) -> bool {
    kept <==> {
        &&& failed.agent is Some && (failed.agent->0)@ == owner.agent@
        &&& failed.workspace@ == owner.workspace@ && failed.sandbox@ == owner.sandbox@ && failed.owner@ == owner.owner@
        &&& failed.status is Failed && failed.revision > 0 && failed.base_commit.spec_bytes().len() > 0
        &&& 0 < then.revision < now.revision && then.log_sequence <= now.log_sequence && 0 < then.next_fence < now.next_fence
        &&& evidence.requester.spec_bytes().len() > 0 && evidence.admitted_at is Some
        &&& evidence.operation && evidence.name && evidence.branch && evidence.open_outcome && evidence.cleanup_debt
    }
}

pub open spec fn apart(earlier: RecoveryLink<'_>, link: RecoveryLink<'_>) -> bool {
    earlier.operation@ != link.operation@ && earlier.original@ != link.original@ && earlier.original@ != link.successor@
}

pub open spec fn fresh_link(links: Seq<RecoveryLink<'_>>, index: int) -> bool {
    links[index].successor@ != links[index].original@
        && forall |i: int| 0 <= i < index ==> #[trigger] apart(links[i], links[index])
}

pub open spec fn follows(links: Seq<RecoveryLink<'_>>, index: int) -> bool {
    links[index - 1].successor@ == links[index].original@
}

pub open spec fn recovery_chain_rule(links: Seq<RecoveryLink<'_>>, current: &str, linked: bool) -> bool {
    linked <==> {
        &&& links.len() <= 64
        &&& forall |i: int| 0 <= i < links.len() ==> (#[trigger] links[i]).kept
        &&& forall |i: int| 0 <= i < links.len() ==> #[trigger] fresh_link(links, i)
        &&& forall |i: int| 1 <= i < links.len() ==> #[trigger] follows(links, i)
        &&& links.len() == 0 || links[links.len() - 1].successor@ == current@
    }
}

pub open spec fn recovery_startup_rule(last: Option<RecoveryStartup<'_>>, fence: u64, operation: &str, own: bool) -> bool {
    own <==> last is Some && last->0.current@ == last->0.successor@ && fence > last->0.admitted_fence
        && operation@ == last->0.operation@
}

pub open spec fn recovery_lease_rule(
    kind: MajorOpKind, last: Option<RecoveryStartup<'_>>, fence: u64, operation: &str, own: bool,
) -> bool {
    own <==> kind is StartAgent && recovery_startup_rule(last, fence, operation, true)
}

} // verus!
