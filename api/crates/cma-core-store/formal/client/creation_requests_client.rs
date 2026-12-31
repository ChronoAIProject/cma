use cma_core_store::creation_evidence::*;
use cma_core_store::creation_legacy::rules::*;
use cma_core_store::creation_requests::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {
    pub fn a_bootstrap_has_its_stored_name() {
        let (sandbox, bootstrap) = (operation_name(LegacyOperation::Sandbox), operation_name(LegacyOperation::AgentBootstrap));
        assert(sandbox@ == "sandbox"@ && bootstrap@ == "agent_bootstrap"@); // checks operation_name_rule with creation_requests_client::a_bootstrap_has_its_stored_name in creation_requests::a_proof_is_stored_under_the_name_of_its_operation
    }

    pub fn a_readable_proof_of_another_identity_is_a_conflict(id: &str, text: &str, other: &str)
        requires exact_legacy_id(id), text@ != other@,
    {
        let asked = ProofFacts { deployment: text, operation: text, epoch: text, day: 7, identity: text };
        let exact = StoredProof { version: 1, facts: asked, generation: id, operation_id: Some(id) };
        let foreign = StoredProof { version: 1, facts: ProofFacts { deployment: text, operation: text, epoch: text, day: 7, identity: other }, generation: id, operation_id: None };
        let late = StoredProof { version: 1, facts: ProofFacts { deployment: text, operation: text, epoch: text, day: 8, identity: text }, generation: id, operation_id: None };
        let (same, conflict, unreadable) = (stored_proof(exact, asked, 1), stored_proof(foreign, asked, 1), stored_proof(late, asked, 1));
        assert(same is Ok && conflict == Err::<(), _>(CreationRefusal::Conflict) && unreadable == Err::<(), _>(CreationRefusal::Unavailable)); // checks stored_proof_rule with creation_requests_client::a_readable_proof_of_another_identity_is_a_conflict in creation_requests::a_proof_is_readable_only_with_the_facts_of_its_request
    }

    pub fn only_a_key_of_the_configured_epoch_is_admitted(epoch: &str, retired: &str)
        requires epoch@ != retired@,
    {
        let key = CreationPeriod { epoch, day: 7 };
        let (own, closed) = (admission_period(Ok(Some(key)), epoch), admission_period(Ok(Some(key)), retired));
        let (absent, refused) = (admission_period(Ok(None), epoch), admission_period(Err(CreationRefusal::Conflict), epoch));
        let ghost none = Ok::<Option<CreationPeriod>, CreationRefusal>(None);
        assert(own is Ok && own->Ok_0 == Some(key) && closed == none && absent == Err::<Option<CreationPeriod>, _>(CreationRefusal::Invalid) && refused == Err::<Option<CreationPeriod>, _>(CreationRefusal::Conflict)); // checks admission_period_rule with creation_requests_client::only_a_key_of_the_configured_epoch_is_admitted in creation_requests::a_key_is_admitted_only_in_the_configured_epoch
    }

    pub fn a_deleted_account_is_refused_and_a_covered_day_is_closed() {
        let (known, unknown) = (admission_end::<u8>(AdmissionSeen::Proof(Some(None))), admission_end::<u8>(AdmissionSeen::Proof(None)));
        let (erasing, kept) = (admission_end::<u8>(AdmissionSeen::Account { erasing: true }), admission_end::<u8>(AdmissionSeen::Account { erasing: false }));
        let (deleted, covered) = (admission_end::<u8>(AdmissionSeen::OwnerDay { covered: false }), admission_end::<u8>(AdmissionSeen::OwnerDay { covered: true }));
        let ghost existing = Some(Ok::<_, CreationRefusal>(CreationStart::<u8>::Existing { operation_id: None }));
        let ghost forbidden = Some(Err::<CreationStart<u8>, _>(CreationRefusal::Forbidden));
        let ghost closed = Some(Ok::<_, CreationRefusal>(CreationStart::<u8>::Closed));
        assert(known == existing && unknown is None && erasing == forbidden && kept is None && deleted == closed && covered is None); // checks admission_end_rule with creation_requests_client::a_deleted_account_is_refused_and_a_covered_day_is_closed in creation_requests::every_read_can_end_an_admission
    }

    pub fn a_lease_ends_two_minutes_after_its_admission() {
        let (none, lease) = (admission_lease(None), admission_lease(Some(1_000)));
        assert(none is None && lease == Some(AdmissionLease { admitted_ms: 1_000, until_ms: 121_000 })); // checks admission_lease_rule with creation_requests_client::a_lease_ends_two_minutes_after_its_admission in creation_requests::a_new_proof_has_a_lease_of_two_minutes
    }

    pub fn an_unknown_commit_gives_no_result(error: u8) {
        let sent = attempt_answer::<u8, u8>(AttemptEnd::Sent(5, CommitResolution::Committed));
        let (again, unknown) = (attempt_answer::<u8, u8>(AttemptEnd::Sent(5, CommitResolution::Retry(error))), attempt_answer::<u8, u8>(AttemptEnd::Sent(5, CommitResolution::Unknown(error))));
        let lost = attempt_answer::<u8, u8>(AttemptEnd::Failed { transient: Some(true), failure: AdmissionFailure::Driver(error) });
        let refused = attempt_answer::<u8, u8>(AttemptEnd::Failed { transient: None, failure: AdmissionFailure::Refused(CreationRefusal::Forbidden) });
        let ghost repeat = Ok::<Option<u8>, CreationRefusal>(None);
        let ghost ends = unknown == Err::<Option<u8>, _>(CreationRefusal::Unavailable) && refused == Err::<Option<u8>, _>(CreationRefusal::Forbidden);
        assert(sent == Ok::<_, CreationRefusal>(Some(5u8)) && again == repeat && lost == repeat && ends); // checks attempt_answer_rule with creation_requests_client::an_unknown_commit_gives_no_result in creation_requests::only_a_confirmed_commit_ends_an_attempt_with_its_result
    }

    pub fn a_foreign_deployment_has_no_bootstrap_here(own: &str, other: &str)
        requires own@ != other@,
    {
        let same = own_bootstrap(RequestScope { operation: LegacyOperation::AgentBootstrap, deployment: own, configured: own });
        let foreign = own_bootstrap(RequestScope { operation: LegacyOperation::AgentBootstrap, deployment: other, configured: own });
        let sandbox = own_bootstrap(RequestScope { operation: LegacyOperation::Sandbox, deployment: own, configured: own });
        assert(same && !foreign && !sandbox); // checks own_bootstrap_rule with creation_requests_client::a_foreign_deployment_has_no_bootstrap_here in creation_requests::only_an_own_bootstrap_has_an_operation
    }

    pub fn an_operation_of_another_day_is_not_the_admitted_one(id: &str, text: &str)
        requires exact_legacy_id(id),
    {
        let proof = AdmittedProof { record_id: text, deployment: text, generation: id, epoch: text, day: 7, operation_id: id, identity: text };
        let own = OriginalRequest { deployment: text, record_id: text, generation: id, epoch: text, period: Some(CreationPeriod { epoch: text, day: 7 }), identity: text };
        let late = OriginalRequest { deployment: text, record_id: text, generation: id, epoch: text, period: Some(CreationPeriod { epoch: text, day: 8 }), identity: text };
        let (admitted, other) = (admitted_operation(proof, own), admitted_operation(proof, late));
        assert(admitted && !other); // checks admitted_operation_rule with creation_requests_client::an_operation_of_another_day_is_not_the_admitted_one in creation_requests::an_operation_is_trusted_only_with_every_fact_of_its_proof
    }

    pub fn a_retired_epoch_only_confirms_a_refusal(epoch: &str, retired: &str)
        requires epoch@ != retired@,
    {
        let key = CreationPeriod { epoch, day: 7 };
        let scope = RequestScope { operation: LegacyOperation::AgentBootstrap, deployment: epoch, configured: epoch };
        let other = RequestScope { operation: LegacyOperation::AgentBootstrap, deployment: retired, configured: epoch };
        let (settle, confirm) = (validation_route(true, scope, Ok(Some(key)), epoch), validation_route(true, scope, Ok(Some(key)), retired));
        let (off, foreign, absent) = (validation_route(false, scope, Ok(Some(key)), epoch), validation_route(true, other, Ok(Some(key)), epoch), validation_route(true, scope, Ok(None), epoch));
        let ghost conflict = Err::<ValidationRoute, _>(CreationRefusal::Conflict);
        let ghost routes = settle == Ok::<_, CreationRefusal>(ValidationRoute::Settle(key)) && confirm == Ok::<_, CreationRefusal>(ValidationRoute::Confirm(key));
        assert(routes && off == conflict && foreign == conflict && absent == Err::<ValidationRoute, _>(CreationRefusal::Invalid)); // checks validation_route_rule with creation_requests_client::a_retired_epoch_only_confirms_a_refusal in creation_requests::a_refusal_is_settled_only_in_the_configured_epoch
    }

    pub fn a_closed_key_takes_no_refusal(fence: u8) {
        let (new, known) = (refusal_work(CreationStart::Acquired(fence)), refusal_work::<u8>(CreationStart::Existing { operation_id: None }));
        let closed = refusal_work::<u8>(CreationStart::Closed);
        let ghost work = new == Ok::<_, CreationRefusal>(RefusalWork::Write(fence)) && known == Ok::<_, CreationRefusal>(RefusalWork::<u8>::Confirm);
        assert(work && closed == Err::<RefusalWork<u8>, _>(CreationRefusal::Conflict)); // checks refusal_work_rule with creation_requests_client::a_closed_key_takes_no_refusal in creation_requests::a_refusal_follows_the_admission_of_its_key
    }

    pub fn a_linked_refusal_confirms_nothing(ids: u8) {
        let same = |code: &u8| -> (same: bool) ensures same == (*code == 3), { *code == 3 };
        let missing = refusal_confirmation::<u8, u8>(None, CreationRefusal::Unavailable, same);
        let pending = refusal_confirmation(Some(FoundProof { ids, state: CreationState::<u8>::Pending, linked: false }), CreationRefusal::Unavailable, same);
        let exact = refusal_confirmation(Some(FoundProof { ids, state: CreationState::Refused { code: 3u8 }, linked: false }), CreationRefusal::Unavailable, same);
        let other = refusal_confirmation(Some(FoundProof { ids, state: CreationState::Refused { code: 4u8 }, linked: false }), CreationRefusal::Unavailable, same);
        let linked = refusal_confirmation(Some(FoundProof { ids, state: CreationState::Refused { code: 3u8 }, linked: true }), CreationRefusal::Unavailable, same);
        let ghost open = Err::<u8, _>(CreationRefusal::Unavailable);
        let ghost conflict = Err::<u8, _>(CreationRefusal::Conflict);
        assert(missing == open && pending == open && exact == Ok::<_, CreationRefusal>(ids) && other == conflict && linked == conflict); // checks refusal_confirmation_rule with creation_requests_client::a_linked_refusal_confirms_nothing in creation_requests::only_the_same_direct_refusal_confirms
    }

    pub fn other_details_are_a_conflict() {
        let (written, lost) = (refusal_evidence(RefusalSeen::Written(true)), refusal_evidence(RefusalSeen::Written(false)));
        let (equal, other) = (refusal_evidence(RefusalSeen::Details(true)), refusal_evidence(RefusalSeen::Details(false)));
        assert(written is Ok && equal is Ok && lost == Err::<(), _>(CreationRefusal::Unavailable) && other == Err::<(), _>(CreationRefusal::Conflict)); // checks refusal_evidence_rule with creation_requests_client::other_details_are_a_conflict in creation_requests::a_lost_refusal_and_other_details_have_their_own_answer
    }

    pub fn an_old_key_is_looked_up_in_the_old_rows(epoch: &str) {
        let key = CreationPeriod { epoch, day: 7 };
        let (old, own, refused) = (lookup_route(Ok(None)), lookup_route(Ok(Some(key))), lookup_route(Err(CreationRefusal::Invalid)));
        let ghost routes = old == Ok::<LookupRoute, CreationRefusal>(LookupRoute::Legacy) && own == Ok::<_, CreationRefusal>(LookupRoute::Proof(key));
        assert(routes && refused == Err::<LookupRoute, _>(CreationRefusal::Invalid)); // checks lookup_route_rule with creation_requests_client::an_old_key_is_looked_up_in_the_old_rows in creation_requests::the_key_decides_where_a_lookup_reads
    }

    pub fn an_unlinked_bootstrap_is_never_published(generation: String, sandbox_id: String, epoch: &str)
        requires forall |text: &str| text@ == sandbox_id@ ==> #[trigger] creation_sandbox_id(text, true),
    {
        let row = ProofRow::<u8> { generation, operation_id: None, state: CreationState::Created { sandbox_id } };
        let lookup = LookupFacts { operation: LegacyOperation::AgentBootstrap, claim: None, requested: None, epoch, configured: epoch };
        let ghost shown = row;
        let answer = proof_answer(row, lookup);
        assert(answer == Err::<ProofAnswer<u8>, _>(CreationRefusal::Unavailable)); // checks proof_answer_rule with creation_requests_client::an_unlinked_bootstrap_is_never_published in creation_requests::a_proof_answers_only_its_own_request
    }

    pub fn a_failed_operation_needs_its_recovery(first: String, second: String, third: String) {
        proof { reveal_strlit("queued"); reveal_strlit("running"); reveal_strlit("ready"); reveal_strlit("waiting_for_connection"); reveal_strlit("failed"); }
        let live = operation_progress::<u8>(Some(StatusRow { version: Some(1), status: Some("running") }), 1, first);
        let failed = operation_progress::<u8>(Some(StatusRow { version: Some(1), status: Some("failed") }), 1, second);
        let old = operation_progress::<u8>(Some(StatusRow { version: Some(0), status: Some("running") }), 1, third);
        let ghost recovery = Ok::<_, CreationRefusal>(CreationOutcome::<u8>::Unknown(LegacyGap::RecoveryRequired));
        assert(live == Ok::<_, CreationRefusal>(CreationOutcome::<u8>::InProgress { operation_id: Some(first) }) && failed == recovery && old == Err::<CreationOutcome<u8>, _>(CreationRefusal::Unavailable)); // checks operation_progress_rule with creation_requests_client::a_failed_operation_needs_its_recovery in creation_requests::a_linked_proof_has_the_progress_of_its_operation
    }

    pub fn a_lease_that_ends_now_is_over() {
        let (live, over) = (direct_progress::<u8>(8, 7), direct_progress::<u8>(7, 7));
        assert(live == (CreationOutcome::<u8>::InProgress { operation_id: None }) && over == CreationOutcome::<u8>::Unknown(LegacyGap::RecoveryRequired)); // checks direct_progress_rule with creation_requests_client::a_lease_that_ends_now_is_over in creation_requests::a_direct_proof_is_in_progress_until_its_lease_ends
    }

    pub fn only_a_closed_and_uncovered_day_proves_absence(text: &str) {
        let (plain, claimed, linked) = (absence_gap(AbsenceSeen::Asked { claim: None, operation: None }), absence_gap(AbsenceSeen::Asked { claim: Some(text), operation: None }), absence_gap(AbsenceSeen::Asked { claim: None, operation: Some(text) }));
        let (open, closed) = (absence_gap(AbsenceSeen::Day { closed: false }), absence_gap(AbsenceSeen::Day { closed: true }));
        let (deleted, kept) = (absence_gap(AbsenceSeen::OwnerDay { covered: false }), absence_gap(AbsenceSeen::OwnerDay { covered: true }));
        let ghost named = claimed == Some(LegacyGap::NoDurableEvidence) && linked == Some(LegacyGap::NoDurableEvidence);
        let ghost uncovered = open == Some(LegacyGap::CoverageUnavailable) && deleted == Some(LegacyGap::CoverageUnavailable);
        assert(plain is None && closed is None && kept is None && named && uncovered); // checks absence_gap_rule with creation_requests_client::only_a_closed_and_uncovered_day_proves_absence in creation_requests::absence_needs_a_closed_day_and_no_later_deletion
    }

    pub fn a_deletion_covers_only_the_days_after_its_request() {
        proof { reveal_strlit("completed"); }
        let none = owner_day(None, 1, 7, || -> Option<u64> requires false, { None });
        let old = owner_day(Some(StatusRow { version: Some(0), status: Some("completed") }), 1, 7, || -> (seconds: Option<u64>) ensures seconds == Some(0u64), { Some(0) });
        let same = owner_day(Some(StatusRow { version: Some(1), status: Some("completed") }), 1, 1, || -> (seconds: Option<u64>) ensures seconds == Some(172_799u64), { Some(172_799) });
        let next = owner_day(Some(StatusRow { version: Some(1), status: Some("completed") }), 1, 2, || -> (seconds: Option<u64>) ensures seconds == Some(172_799u64), { Some(172_799) });
        let ghost unreadable = Err::<bool, _>(CreationRefusal::Unavailable);
        assert(none == Ok::<_, CreationRefusal>(true) && old == unreadable && same == Ok::<_, CreationRefusal>(false) && next == Ok::<_, CreationRefusal>(true)); // checks owner_day_rule with creation_requests_client::a_deletion_covers_only_the_days_after_its_request in creation_requests::a_deletion_covers_only_later_days
    }
}
