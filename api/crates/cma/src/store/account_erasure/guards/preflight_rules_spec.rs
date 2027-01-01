verus! {

pub open spec fn erasure_preflight_billing_rule(
    checked: bool, no_sandboxes: bool, reads: BillingReads,
) -> bool {
    &&& (reads is Skip) == checked
    &&& (reads is Usage) == (!checked && no_sandboxes)
    &&& (reads is LinkedThenUsage) == (!checked && !no_sandboxes)
}

pub open spec fn erasure_sandbox_preflight_rule(
    archive: bool, remains: bool, unfinished: bool, next: SandboxPreflight,
) -> bool {
    match next {
        SandboxPreflight::ArchiveHold => archive,
        SandboxPreflight::PhysicalHold => !archive && remains,
        SandboxPreflight::InspectLease { waiting } => !archive && !remains && waiting == unfinished,
    }
}

pub open spec fn erasure_legacy_credentials_rule(sealed: bool, next: LegacyCredentialProbe) -> bool {
    match next {
        LegacyCredentialProbe::Read => !sealed,
        LegacyCredentialProbe::Skip => sealed,
    }
}

pub open spec fn erasure_missing_legacy_key_rule(
    candidate: &str, retained: &[String], missing: bool,
) -> bool {
    missing <==> (forall |index: int| 0 <= index < retained@.len() ==> #[trigger] retained@[index]@ != candidate@)
}

pub open spec fn erasure_sandbox_filter_rule<C>(
    waiting: bool, claim: Option<C>, action: SandboxDeleteFilter<C>,
) -> bool {
    match action {
        SandboxDeleteFilter::Hold => waiting,
        SandboxDeleteFilter::RequireClaim(exact) => !waiting && claim == Some(exact),
        SandboxDeleteFilter::RequireUnclaimed => !waiting && claim is None,
    }
}


pub open spec fn is_pending(observation: PreflightObservation) -> bool {
    match observation {
        PreflightObservation::SandboxUnfinished(unfinished) => unfinished,
        PreflightObservation::PendingKeys(count) => count != 0,
        PreflightObservation::OwnerSettled(settled) => !settled,
    }
}

pub open spec fn erasure_preflight_progress_rule(
    prior_waiting: bool, prior_has_more: bool, observations: Seq<PreflightObservation>,
    progress: PreflightProgress,
) -> bool {
    let pending = exists |i: int| 0 <= i < observations.len()
        && is_pending(#[trigger] observations[i]);
    &&& progress.waiting == (prior_waiting || pending)
    &&& progress.has_more == (prior_has_more || progress.waiting)
}

pub open spec fn erasure_pending_keys_rule(
    prior: Seq<String>, discovered: Seq<String>, retained: Seq<String>,
) -> bool {
    retained =~= prior + discovered
}

}
