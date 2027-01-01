use crate::work_lease_renewal::rules::choose_time;
verus! {

pub open spec fn retain_work_step_rule(
    lifecycle: bool, work: Option<WorkFormatFields>, result: bool,
) -> bool {
    result <==> (lifecycle && (work matches Some(fields)
        && !fields.authority_protocol && !fields.historical_step))
}

pub open spec fn acquisition_short_rule(protocol: Option<&str>, result: bool) -> bool {
    result <==> (protocol matches Some(name) && name@ == "renewed_v1"@)
}

/// The claim fields of one side. Equal numbers stand for equal BSON values.
pub struct ClaimSide {
    pub holder: int,
    pub fence: int,
    pub expiry: int,
}

pub open spec fn same_identity(field: LeaseIdentity, stored: ClaimSide, submitted: ClaimSide) -> bool {
    match field {
        LeaseIdentity::Holder => stored.holder == submitted.holder,
        LeaseIdentity::Fence => stored.fence == submitted.fence,
    }
}

pub open spec fn expiry_from(source: ValueSource, stored: ClaimSide, submitted: ClaimSide) -> int {
    match source {
        ValueSource::Stored => stored.expiry,
        ValueSource::Submitted => submitted.expiry,
    }
}

pub open spec fn replaced_expiry(plan: ExpirySource, stored: ClaimSide, submitted: ClaimSide) -> int {
    if same_identity(plan.same_claim@[0], stored, submitted) && same_identity(plan.same_claim@[1], stored, submitted) {
        expiry_from(plan.on_same_claim, stored, submitted)
    } else {
        expiry_from(plan.otherwise, stored, submitted)
    }
}

/// The submitted expiry counts only for another holder or another fence.
pub open spec fn expiry_source_rule(plan: ExpirySource) -> bool {
    forall |stored: ClaimSide, submitted: ClaimSide| #[trigger] replaced_expiry(plan, stored, submitted) == (
        if (stored.holder, stored.fence) == (submitted.holder, submitted.fence) { stored.expiry } else { submitted.expiry }
    )
}

/// The version and the protocol after the write.
pub open spec fn promoted_row(plan: PromotionPlan, stored: int, submitted: int, protocol: Option<Seq<char>>) -> (int, Option<Seq<char>>) {
    let promoted = stored == plan.promoted_version;
    let own = submitted == plan.own_versions@[0] || submitted == plan.own_versions@[1] || submitted == plan.own_versions@[2];
    (
        if promoted && !own { plan.promoted_version as int } else { submitted },
        if promoted { Some(plan.protocol@) } else { protocol },
    )
}

/// A row of version 3 keeps its protocol always and its version unless the submitted one has its own provenance.
pub open spec fn promotion_rule(migration: i64, image_origin: i64, managed_machine: i64, plan: PromotionPlan) -> bool {
    forall |stored: int, submitted: int, protocol: Option<Seq<char>>|
        #[trigger] promoted_row(plan, stored, submitted, protocol) == (
            if stored == 3 && submitted != migration && submitted != image_origin && submitted != managed_machine { 3 } else { submitted },
            if stored == 3 { Some("renewed_v1"@) } else { protocol },
        )
}

pub open spec fn short_deadline(term: ShortTerm, expiry: int, now: int) -> int {
    choose_time(term.operator@, expiry, now + term.seconds)
}

/// The earlier of the submitted expiry and 15 seconds after the server clock.
pub open spec fn short_term_rule(term: ShortTerm) -> bool {
    forall |expiry: int, now: int| #[trigger] short_deadline(term, expiry, now) == (
        if expiry - now >= 15 { now + 15 } else { expiry }
    )
}
}
