use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn boot_digit(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn boot_id_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> bytes.len() == 32 && (forall |i: int| 0 <= i < bytes.len() ==> boot_digit(bytes[i]))
}

pub open spec fn open_authority_rule(
    fields: usize, runtime: Option<&LaterRuntime<'_>>, sandbox: &str, retained: Option<&LaterRuntime<'_>>, result: AuthorityStanding,
) -> bool {
    let named = runtime->0;
    let valid = {
        &&& runtime is Some && fields == 2
        &&& named.sandbox@ == sandbox@
        &&& boot_id_rule(named.boot.spec_bytes(), true)
    };
    let same = {
        &&& retained is Some
        &&& retained->0.sandbox@ == sandbox@ && retained->0.generation == named.generation
        &&& retained->0.home@ == named.home@ && retained->0.boot@ == named.boot@
    };
    match result {
        AuthorityStanding::Invalid => !valid,
        AuthorityStanding::Stale => valid && !same,
        AuthorityStanding::Current => valid && same,
    }
}

#[verifier::prophetic]
pub open spec fn open_recorded_rule<F: FnOnce() -> bool>(slot: &str, agent: &str, intact: F, result: bool) -> bool {
    if slot@ == agent@ { intact.ensures((), result) } else { !result }
}

pub open spec fn next_open(accepted: &AcceptedRestart<'_>, open: &RecordedOpen<'_>) -> bool {
    &&& accepted.incarnation > 1 && open.incarnation == Some(accepted.incarnation)
    &&& accepted.origin is Some
    &&& crate::agent_control_lineage::rules::lineage_text_rule(open.resume, accepted.origin->0.conversation, true)
}

#[verifier::prophetic]
pub open spec fn open_continues_rule<F: FnOnce() -> bool>(
    agent: &str, accepted: &AcceptedRestart<'_>, open: &RecordedOpen<'_>, intact: F, result: bool,
) -> bool {
    if next_open(accepted, open) { open_recorded_rule(open.slot, agent, intact, result) } else { !result }
}

pub open spec fn process_untouched_rule(receipts: Seq<LedgerEntry<'_>>, result: bool) -> bool {
    result <==> forall |i: int| 0 <= i < receipts.len() ==> receipts[i].effect is Other
}

#[verifier::prophetic]
pub open spec fn restart_ledger_rule<F: FnOnce() -> bool>(
    agent: &str, accepted: &AcceptedRestart<'_>, open: Option<&RecordedOpen<'_>>, debts: Seq<LedgerEntry<'_>>,
    receipts: Seq<LedgerEntry<'_>>, intact: F, result: bool,
) -> bool {
    match open {
        Some(open) => {
            let unresolved = {
                &&& debts.len() == 1 && debts[0].effect is Open
                &&& debts[0].operation@ == open.operation@ && debts[0].digest@ == open.digest@
                &&& process_untouched_rule(receipts, true)
            };
            if unresolved { open_continues_rule(agent, accepted, open, intact, result) } else { !result }
        },
        None => result <==> debts.len() == 0,
    }
}

pub open spec fn restart_running_rule(status: AgentStatus, requested: Option<&str>, result: bool) -> bool {
    result <==> status is Restarting && requested is None
}

pub open spec fn teardown_present_rule<V>(status: AgentStatus, stored: Option<V>, result: Option<V>) -> bool {
    result == (if status is Restarting { stored } else { None })
}

#[verifier::prophetic]
pub open spec fn teardown_requested_rule<F: FnOnce() -> bool>(
    request: &TeardownRequest<'_>, agent: &ControlSubject<'_>, revision: u64, reason: Option<&str>, accepted: &AcceptedRestart<'_>,
    same_predecessor: F, result: bool,
) -> bool {
    let asked = {
        &&& crate::agent_control_receipt::rules::receipt_subject_rule(&request.subject, agent, request.revision, revision, true)
        &&& request.status is Restarting
        &&& accepted.revision <= request.expected && request.expected + 1 == request.revision
        &&& match request.reason {
            Some(asked) => crate::agent_control_lineage::rules::lineage_text_rule(reason, asked, true),
            None => crate::agent_control_lineage::rules::lineage_text_rule(reason, "owner", true),
        }
        &&& request.restart@ == accepted.operation@
    };
    if asked { same_predecessor.ensures((), result) } else { !result }
}

}
