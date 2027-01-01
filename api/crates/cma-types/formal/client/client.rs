use cma_types::pressure::{
    policy_result, settings, InvalidPressurePolicy as Bad, MemoryPressurePolicy as Policy,
};
use cma_types::{admission::CapacityKind, resource_access::*, *};
use vstd::prelude::*;

verus! {
pub fn check_activity_id_text(suffix: &str) {
    let text = activity::activity_id_text(suffix);
    assert(text@ == "act_"@ + suffix@);
    let concrete = activity::activity_id_text("a1");
    proof { reveal_strlit("act_"); reveal_strlit("a1"); reveal_strlit("act_a1"); }
    assert(concrete@ == "act_a1"@); // checks activity_id_text_result with check_activity_id_text in checks::activity::activity_values
    let empty = activity::activity_id_text("");
    proof { reveal_strlit(""); }
    assert(empty@ == "act_"@);
}

pub fn check_result_label() {
    let actual = ActivityResult::Succeeded.as_str();
    assert(actual@ == "succeeded"@); // checks result_label with check_result_label in checks::activity::activity_values
    let actual = ActivityResult::Refused.as_str();
    assert(actual@ == "refused"@);
    let actual = ActivityResult::Failed.as_str();
    assert(actual@ == "failed"@);
    assert(actual@ != "succeeded"@);
    assert(activity::result_label(ActivityResult::Succeeded, "succeeded"));
    assert(!activity::result_label(ActivityResult::Succeeded, "refused"));
}

pub fn check_channel_label() {
    let actual = ActivityChannel::Web.as_str();
    assert(actual@ == "web"@); // checks channel_label with check_channel_label in checks::activity::activity_values
    let actual = ActivityChannel::Api.as_str();
    assert(actual@ == "api"@);
    let actual = ActivityChannel::Cli.as_str();
    assert(actual@ == "cli"@);
    let actual = ActivityChannel::Sdk.as_str();
    assert(actual@ == "sdk"@);
    let actual = ActivityChannel::Service.as_str();
    assert(actual@ == "service"@);
    let actual = ActivityChannel::Unknown.as_str();
    assert(actual@ == "unknown"@);
    assert(actual@ != "web"@);
    assert(activity::channel_label(ActivityChannel::Web, "web"));
    assert(!activity::channel_label(ActivityChannel::Web, "api"));
}

pub fn check_detail_label() {
    let actual = DetailKey::Runtime.as_str();
    assert(actual@ == "runtime"@); // checks detail_label with check_detail_label in checks::details::detail_names_order_and_projection
    let actual = DetailKey::Model.as_str();
    assert(actual@ == "model"@);
    let actual = DetailKey::ResourceName.as_str();
    assert(actual@ == "resource_name"@);
    let actual = DetailKey::Subject.as_str();
    assert(actual@ == "subject"@);
    let actual = DetailKey::ServiceId.as_str();
    assert(actual@ == "service_id"@);
    let actual = DetailKey::SkillId.as_str();
    assert(actual@ == "skill_id"@);
    let actual = DetailKey::Cursor.as_str();
    assert(actual@ == "cursor"@);
    let actual = DetailKey::Limit.as_str();
    assert(actual@ == "limit"@);
    let actual = DetailKey::Status.as_str();
    assert(actual@ == "status"@);
    let actual = DetailKey::Setting.as_str();
    assert(actual@ == "setting"@);
    let actual = DetailKey::CorrelationId.as_str();
    assert(actual@ == "correlation_id"@);
    let actual = DetailKey::AuthorizationGrantId.as_str();
    assert(actual@ == "authorization_grant_id"@);
    let actual = DetailKey::Revision.as_str();
    assert(actual@ == "revision"@);
    let actual = DetailKey::ProfileKind.as_str();
    assert(actual@ == "profile_kind"@);
    let actual = DetailKey::Visibility.as_str();
    assert(actual@ == "visibility"@);
    let actual = DetailKey::ActivityChannel.as_str();
    assert(actual@ == "activity_channel"@);
    let actual = DetailKey::RequestId.as_str();
    assert(actual@ == "request_id"@);
    let actual = DetailKey::RequestMethod.as_str();
    assert(actual@ == "request_method"@);
    let actual = DetailKey::RequestRoute.as_str();
    assert(actual@ == "request_route"@);
    let actual = DetailKey::CredentialKind.as_str();
    assert(actual@ == "credential_kind"@);
    let actual = DetailKey::ActorScope.as_str();
    assert(actual@ == "actor_scope"@);
    let actual = DetailKey::ScopeOwner.as_str();
    assert(actual@ == "scope_owner"@);
    let actual = DetailKey::HttpStatus.as_str();
    assert(actual@ == "http_status"@);
    let actual = DetailKey::DurationMs.as_str();
    assert(actual@ == "duration_ms"@);
    let actual = DetailKey::GatewayAuditWriter.as_str();
    assert(actual@ == "gateway_audit_writer"@);
    assert(actual@ != "runtime"@);
    assert(activity_detail::detail_label(DetailKey::Runtime, "runtime"));
    assert(!activity_detail::detail_label(DetailKey::Runtime, "model"));
}

pub fn check_debt_label() {
    let actual = CompensationDebtKind::CredentialRevoke.as_str();
    assert(actual@ == "credential_revoke"@); // checks debt_label with check_debt_label in checks::operations::generation_keys_and_debt_scope
    let actual = CompensationDebtKind::ChannelUnbind.as_str();
    assert(actual@ == "channel_unbind"@);
    let actual = CompensationDebtKind::HomeStorageRelease.as_str();
    assert(actual@ == "home_storage_release"@);
    let actual = CompensationDebtKind::PoolClaimCleanup.as_str();
    assert(actual@ == "pool_claim_cleanup"@);
    assert(actual@ != "credential_revoke"@);
    assert(operation_keys::debt_label(CompensationDebtKind::CredentialRevoke, "credential_revoke"));
    assert(!operation_keys::debt_label(CompensationDebtKind::CredentialRevoke, "channel_unbind"));
}

pub fn check_outbox_label() {
    let actual = OutboxStatus::GuardPending.as_str();
    assert(actual@ == "guard_pending"@); // checks outbox_label with check_outbox_label in checks::operations::durable_names_and_status
    let actual = OutboxStatus::Pending.as_str();
    assert(actual@ == "pending"@);
    let actual = OutboxStatus::Settled.as_str();
    assert(actual@ == "settled"@);
    let actual = OutboxStatus::DeadLetter.as_str();
    assert(actual@ == "dead_letter"@);
    assert(actual@ != "guard_pending"@);
    assert(operation_keys::outbox_label(OutboxStatus::GuardPending, "guard_pending"));
    assert(!operation_keys::outbox_label(OutboxStatus::GuardPending, "pending"));
}

pub fn check_capacity_code() {
    let actual = CapacityKind::Registrations.code();
    assert(actual@ == "registration_closed"@); // checks capacity_code with check_capacity_code in checks::contracts::capacity_and_core_errors
    let actual = CapacityKind::RetainedHomes.code();
    assert(actual@ == "sandbox_capacity_unavailable"@);
    let actual = CapacityKind::ActiveSessions.code();
    assert(actual@ == "session_capacity_unavailable"@);
    assert(actual@ != "registration_closed"@);
}

pub fn check_capacity_guidance() {
    let actual = CapacityKind::Registrations.guidance();
    assert(actual@ == "New sign-ups are temporarily closed. Existing accounts are unaffected."@); // checks capacity_guidance with check_capacity_guidance in checks::contracts::capacity_and_core_errors
    let actual = CapacityKind::RetainedHomes.guidance();
    assert(actual@ == "Sandbox capacity is temporarily unavailable. Retry later."@);
    let actual = CapacityKind::ActiveSessions.guidance();
    assert(actual@ == "Active session capacity is temporarily unavailable. Retry later."@);
    assert(actual@ != "New sign-ups are temporarily closed. Existing accounts are unaffected."@);
}

pub fn check_policy() {
    let ok = Policy::new(850, 800, 2, 3, 60);
    assert(ok.is_ok()); // checks policy_result as policy with check_policy in checks::pressure::pressure_rules_in_order
    assert(settings(ok->Ok_0) == (850u16, 800u16, 2u16, 3u16, 60u32));
    assert(!policy_result(850, 800, 2, 3, 60, Err(Bad::ThresholdOutOfRange {got: 850})));
    let first = Policy::new(1001, 1001, 0, 0, 0);
    assert(first == Err::<Policy, _>(Bad::ThresholdOutOfRange { got: 1001 }));
    assert(!policy_result(1001, 1001, 0, 0, 0, Ok(ok->Ok_0)));
    let reversed = Policy::new(1, 2, 1, 0, 0);
    assert(reversed == Err::<Policy, _>(Bad::BandTooNarrow { enter: 1, exit: 2, width: 0, min: 50 }));
    let narrow = Policy::new(99, 50, 1, 0, 0);
    assert(narrow == Err::<Policy, _>(Bad::BandTooNarrow { enter: 99, exit: 50, width: 49, min: 50 }));
    let single = Policy::new(50, 0, 1, 0, 0);
    assert(single == Err::<Policy, _>(Bad::EntryIsACrossing { got: 1 }));
    let easy = Policy::new(50, 0, 2, 1, 0);
    assert(easy == Err::<Policy, _>(Bad::LeavingIsEasierThanEntering { enter: 2, exit: 1 }));
    let short = Policy::new(50, 0, 2, 2, 59);
    assert(short == Err::<Policy, _>(Bad::SettleTooShort { got: 59, min: 60 }));
    let p = ok.unwrap();
    let high = p.enter_permille();
    let low = p.exit_permille();
    let enter = p.enter_samples();
    let exit = p.exit_samples();
    let seconds = p.settle_seconds();
    assert(high == 850 && high != 800); // checks reads_enter_permille as enter_permille with check_policy in checks::pressure::validated_policy_forms
    assert(low == 800 && low != 850); // checks reads_exit_permille as exit_permille with check_policy in checks::pressure::validated_policy_forms
    assert(enter == 2 && enter != 3); // checks reads_enter_samples as enter_samples with check_policy in checks::pressure::validated_policy_forms
    assert(exit == 3 && exit != 2); // checks reads_exit_samples as exit_samples with check_policy in checks::pressure::validated_policy_forms
    assert(seconds == 60 && seconds != 59); // checks reads_settle_seconds as settle_seconds with check_policy in checks::pressure::validated_policy_forms
}

pub fn check_ids() {
    let id = ids::SubjectId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@); // checks id_text with check_ids in checks::basics::opaque_identifiers
    let id = ids::ServiceId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::SkillId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::SandboxCommandId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::SandboxId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::WorkspaceId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::WorktreeId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::AgentId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::AgentCommandId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::AgentResponseId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::AgentProfileId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::WorkspaceProfileId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::SandboxProfileId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::TriggerId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::PublicTriggerId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::PlacementId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::LaunchId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::GuildShareId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::GuildLaunchGrantId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::GuildLaunchUseId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    let id = ids::ServiceHandoffId("example".to_owned());
    let text = id.as_str();
    assert(text@ == "example"@ && text@ != ""@);
    assert(ids::id_text(&id.0, "example"));
    assert(!ids::id_text(&id.0, ""));
}

pub fn check_generated_identifier_text() {
    let result = ids::generated_identifier_text("cmd_", "7");
    proof {
        reveal_strlit("cmd_");
        reveal_strlit("7");
        reveal_strlit("cmd_7");
    }
    assert(result@ =~= "cmd_7"@); // checks generated_identifier_text_rule with check_generated_identifier_text in checks::basics::generated_identifier_text_preserves_both_parts
}

pub fn check_owned_identifier_text() {
    let subject = ids::SubjectId::from_text(" owner ".to_owned());
    let service = ids::ServiceId::from_text("service:α".to_owned());
    let skill = ids::SkillId::from_text("skill:native".to_owned());
    proof {
        reveal_strlit(" owner ");
        reveal_strlit("service:α");
        reveal_strlit("skill:native");
    }
    assert(subject.0@ =~= " owner "@ && service.0@ =~= "service:α"@ && skill.0@ =~= "skill:native"@); // checks owned_identifier_text_rule with check_owned_identifier_text in checks::basics::owned_identifier_constructors_preserve_complete_text
}

pub fn check_pages() {
    let request = PageRequest::default();
    assert(request.limit == 50 && request.cursor.is_none()); // checks first_page with check_pages in checks::basics::page_then_cursor_then_search
    assert(paging::first_page(request));
    assert(!paging::first_page(PageRequest { limit: 51, cursor: None }));
    let items = vec![4u8, 1, 4];
    let next = Some("more".to_owned());
    let page = Page::new(items, next);
    assert(page.items@ == seq![4u8, 1u8, 4u8] && page.next_cursor.is_some()); // checks same_page as page with check_pages in checks::basics::page_then_cursor_then_search
    assert(paging::same_page(items, next, page));
    assert(!paging::same_page(items, None, page));
}

pub fn check_audience() {
    let person = SubjectId("one".to_owned());
    let other = SubjectId("two".to_owned());
    let public = AgentShareAudience::Public;
    let open = public.allows_subject(&person);
    assert(open); // checks subject_allowed with check_audience in checks::access::shares::audience_and_link_limits
    let none = public.organization();
    assert(none.is_none());
    let org = AgentShareAudience::Organization { organization_id: other.clone() };
    let some = org.organization();
    assert(some.is_some() && some->Some_0.0@ == "two"@); // checks audience_org with check_audience in checks::access::shares::audience_and_link_limits
    let subjects = vec![person.clone()];
    assert(subjects@[0].0@ == person.0@);
    let list = AgentShareAudience::Users { subjects };
    let allowed = list.allows_subject(&person);
    let rejected = list.allows_subject(&other);
    assert(match list { AgentShareAudience::Users { subjects: s } => s@[0].0@ == person.0@, _ => false });
    assert(allowed);
    assert(person.0@ != other.0@);
    assert(!rejected);
}

pub fn check_recipient() {
    let mut share = ResourceShare {
        id: String::new(), owner: ResourceOwner::Person { subject: SubjectId(String::new()) },
        selector: ResourceSelector::Agent { agent_id: AgentId(String::new()) },
        target_org_id: SubjectId("org".to_owned()), link: None, mode: ShareMode::View,
        issuer_actor: ResourceActor::Human { subject: SubjectId(String::new()) },
        created_at: String::new(), revoked_at: None, revision: 1,
    };
    let recipient = share.organization_recipient();
    assert(recipient.is_some() && recipient->Some_0.0@ == "org"@); // checks share_org with check_recipient in checks::access::shares::share_records_and_recipients
    share.link = Some(AgentShareLink {
        audience: AgentShareAudience::Public, token_sha256: String::new(), accepted_subjects: Vec::new(),
    });
    let nobody = share.organization_recipient();
    assert(nobody.is_none());
}

pub fn check_selector() {
    let mut scope = ResourceScope {
        sandbox_id: SandboxId("s".to_owned()), agent_id: None,
        owner: ResourceOwner::Person { subject: SubjectId(String::new()) },
        sharing_isolation: SharingIsolation::Unproved,
    };
    let agent = ResourceSelector::Agent { agent_id: AgentId("a".to_owned()) };
    let missing = agent.covers(&scope);
    assert(!missing); // checks covers_scope as covers with check_selector in checks::access::role_capability_and_target_forms
    scope.agent_id = Some(AgentId("a".to_owned()));
    let present = agent.covers(&scope);
    assert(present);
    let selected = agent.target();
    assert(selected is Agent && !(selected is Sandbox));
    assert(match selected { ResourceTarget::Agent{agent_id} => agent_id.0@ == "a"@, _ => false }); // checks selected_target as target with check_selector in checks::access::role_capability_and_target_forms
    let sandbox = ResourceSelector::Sandbox { sandbox_id: SandboxId("s".to_owned()) };
    let covered = sandbox.covers(&scope);
    assert(covered);
    let target = sandbox.target();
    assert(target is Sandbox && !(target is Agent));
    assert(match target { ResourceTarget::Sandbox{sandbox_id} => sandbox_id.0@ == "s"@, _ => false });
}

pub fn check_errors() {
    let denied = CoreError::Forbidden.code();
    assert(denied@ == "forbidden"@); // checks error_code as error with check_errors in checks::contracts::capacity_and_core_errors
    assert(!error::error_code(&CoreError::Forbidden, "admission_paused"));
    let full = CoreError::AdmissionCapacity(CapacityKind::RetainedHomes).code();
    assert(full@ == "sandbox_capacity_unavailable"@);
    let bad = CoreError::InvalidRequest(String::new()).code();
    assert(bad@ == "invalid_request"@);
    let actual = CoreError::AdmissionPaused.code();
    assert(actual@ == "admission_paused"@);
    let actual = CoreError::AdmissionCeilingsWritesUnavailable.code();
    assert(actual@ == "admission_ceilings_writes_unavailable"@);
    let actual = CoreError::AdmissionControlWritesUnavailable.code();
    assert(actual@ == "admission_control_writes_unavailable"@);
    let actual = CoreError::ModelBudgetWritesUnavailable.code();
    assert(actual@ == "model_budget_writes_unavailable"@);
    let actual = CoreError::AdmissionCapacity(CapacityKind::Registrations).code();
    assert(actual@ == "registration_closed"@);
    let actual = CoreError::AdmissionCapacity(CapacityKind::ActiveSessions).code();
    assert(actual@ == "session_capacity_unavailable"@);
    let actual = CoreError::InvalidState(String::new()).code();
    assert(actual@ == "invalid_state"@);
    let actual = CoreError::RuntimeUnavailable(String::new()).code();
    assert(actual@ == "runtime_unavailable"@);
    let actual = CoreError::RuntimeRefused(String::new()).code();
    assert(actual@ == "runtime_refused"@);
    let actual = CoreError::ServiceNotGranted(String::new()).code();
    assert(actual@ == "service_not_granted"@);
    let actual = CoreError::ServiceCatalogUnavailable(String::new()).code();
    assert(actual@ == "service_catalogue_unavailable"@);
    let actual = CoreError::SkillCatalogUnavailable(String::new()).code();
    assert(actual@ == "skill_catalogue_unavailable"@);
    let actual = CoreError::InvalidPressurePolicy(Bad::EntryIsACrossing { got: 1 }).code();
    assert(actual@ == "invalid_pressure_policy"@);
}

pub fn check_retention() {
    let page = Page { items: vec![5u8], next_cursor: Some("a".to_owned()) };
    let retention = Some(ActivityRetention { days: 3, policy_retained_from: String::new(), includes_older_history: true });
    let kept = ActivityPage::new(page, retention);
    assert(kept.items@ == seq![5u8] && kept.next_cursor == page.next_cursor); // checks retained_page as retention with check_retention in checks::activity::retention_and_mapping
    assert(kept.retention == retention && kept.retention.is_some());
    let empty = ActivityPage::new(Page { items: Vec::<u8>::new(), next_cursor: None }, None);
    assert(empty.retention.is_none() && empty.items@.len() == 0);
}

pub fn check_default() {
    let mut q = ActivityQuery::default();
    assert(q.limit == 50 && q.cursor.is_none() && !q.requests_only); // checks unfiltered with check_default in checks::activity::summary_and_filter_forms
    assert(activity::unfiltered(q));
    q.limit = 49;
    assert(!activity::unfiltered(q));
}

pub fn check_shipped() {
    let p = Policy::default();
    assert(settings(p) == (800u16, 700u16, 5u16, 15u16, 120u32)); // checks shipped with check_shipped in checks::pressure::validated_policy_forms
    let other = Policy::new(800, 700, 5, 15, 121);
    assert(other.is_ok());
    assert(!pressure::shipped(other->Ok_0));
}

pub fn check_wire() {
    let p = Policy::new(900, 800, 3, 4, 60);
    assert(p.is_ok());
    assert(pressure::encode_policy(p->Ok_0, (900, 800, 3, 4, 60))); // checks encode_policy as encode with check_wire in checks::pressure::validated_policy_forms
    assert(!pressure::encode_policy(p->Ok_0, (900, 800, 3, 4, 61)));
    assert(pressure::decode_policy((900, 800, 3, 4, 60), p)); // checks decode_policy as decode with check_wire in checks::pressure::validated_policy_forms
    assert(!pressure::decode_policy((900, 800, 3, 4, 59), p));
    assert(pressure::decode_policy((900, 800, 3, 4, 59), Err(Bad::SettleTooShort { got: 59, min: 60 })));
}

pub fn check_edge() {
    let opened = CpuPressureTransition::Opened { used_millis: 3, limit_millis: 4, occupancy_permille: 750 };
    let closed = CpuPressureTransition::Closed { peak_millis: 5, limit_millis: 4, peak_permille: 999, duration_seconds: 60 };
    assert(pressure::cpu_edge((true, 3, 4, 750, 0), opened));
    assert(!pressure::cpu_edge((false, 3, 4, 750, 0), opened));
    assert(4294967301u64 as u32 == 5u32) by(bit_vector);
    assert(pressure::cpu_edge((false, 4294967301, 4, 999, 60), closed)); // checks cpu_edge with check_edge in checks::transitions::independent_peak_units_and_missing_cpu_samples
    assert(!pressure::cpu_edge((false, 5, 4, 999, 61), closed));
}

pub fn check_caller(auth: Authorization) {
    let who = SubjectId("person".to_owned());
    let c = Caller::new(who, auth);
    assert(c.subject.0@ == "person"@ && c.authorization == auth); // checks bound as caller with check_caller in checks::contracts::caller_and_grant_equality
    let other = SubjectId("other".to_owned());
    assert(!authz::bound(other, auth, c));
}

pub fn check_allocation_name_text() {
    let name = DeterministicKeyTree::runtime_allocation_name("sbx:é");
    proof { reveal_strlit("sbx-"); reveal_strlit("sbx:é"); reveal_strlit("sbx-sbx:é"); }
    assert(name@ =~= "sbx-sbx:é"@); // checks allocation_name_text with check_allocation_name_text in checks::operations::durable_names_and_status
}

pub fn check_operation_digest_text(input: &[u8; 32]) {
    let result = operation_keys::operation_digest_text(input);
    let ghost alphabet = seq!['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f'];
    let ghost expected = result@.len() == 64 && forall |i: int| 0 <= i < 32 ==> {
        let byte = #[trigger] input@[i] as int;
        result@[2 * i] == alphabet[byte / 16] && result@[2 * i + 1] == alphabet[byte % 16]
    };
    assert(expected); // checks operation_digest_text_rule with check_operation_digest_text in checks::operations::ingress_and_shards
}

pub fn check_delegated_grant_input() {
    let text = delegated_grant_input("é\0k");
    proof { reveal_strlit("cma-delegated-custody\0"); reveal_strlit("é\0k"); reveal_strlit("cma-delegated-custody\0é\0k"); }
    assert(text@ =~= "cma-delegated-custody\0é\0k"@); // checks delegated_input_text with check_delegated_grant_input in checks::access::context_and_errors
}

pub fn check_deterministic_key_tree() {
    let tree = DeterministicKeyTree::from_identity(" r ".to_owned(), " x ".to_owned(), 7);
    proof { reveal_strlit(" r "); reveal_strlit(" x "); }
    assert(operation_keys::tree_identity(&tree) == (" r "@, " x "@, 7u64)); // checks deterministic_key_tree_identity with check_deterministic_key_tree in checks::operations::operation_identity_and_outcome_payloads
}

pub fn check_key(key: &DerivedOpKey) {
    let borrowed = key.as_str();
    assert(borrowed@ == operation_keys::key_value(key)@); // checks stored_key with check_key in checks::operations::generation_keys_and_debt_scope
    let text = "0123ab".to_owned();
    assert(operation_keys::stored_key(&text, "0123ab"));
    assert(!operation_keys::stored_key(&text, "0123"));
}

pub fn check_visible() {
    let good = [33u8, 126u8];
    let bad = [33u8, 127u8];
    let accepted = operation::valid_idempotency_key(&good);
    let refused = operation::valid_idempotency_key(&bad);
    assert(accepted); // checks visible_key with check_visible in checks::operations::visible_ascii_and_claims
    assert(!refused);
    assert(!operation::visible_key(&[]));
    assert(!operation::visible_key(&[32u8]));
    assert(operation::visible_key(&[126u8]));
}

pub fn check_authority() {
    let ghost none = Set::<Capability>::empty();
    let ghost one = none.insert(Capability::CreateSandbox);
    assert(authz::grants_nothing(none));
    assert(one.contains(Capability::CreateSandbox));
    assert(!none.contains(Capability::CreateSandbox));
    assert(!authz::grants_nothing(one));
    assert(authz::authorized(one, Capability::CreateSandbox, true)); // checks authorized as authorized_membership with check_authority in checks::basics::capabilities_are_ordered_and_independent definition of authz::permissions::allows
    assert(!authz::authorized(one, Capability::ReadEventLog, true));
    assert(authz::authorized(one, Capability::ReadEventLog, false));
    assert(!authz::authorized(one, Capability::CreateSandbox, false));
}

pub fn check_detail_map(key: DetailKey) {
    let detail = ActivityDetail::new();
    assert(activity_detail::entries(&detail) == Map::<DetailKey, String>::empty()); // checks empty_detail with check_detail_map in checks::details::detail_names_order_and_projection
    assert(!activity_detail::entries(&detail).dom().contains(key));
}

pub fn check_default_detail(key: DetailKey) {
    let detail = ActivityDetail::default();
    assert(!activity_detail::entries(&detail).dom().contains(key)); // checks default_detail with check_default_detail in checks::details::detail_names_order_and_projection
    assert(activity_detail::entries(&detail) == Map::<DetailKey, String>::empty());
}

pub fn check_detail_examples() {
    let text = "one".to_owned();
    let ghost m = Map::<DetailKey, String>::empty();
    let ghost full = m.insert(DetailKey::Model, text);
    assert(activity_detail::empty_detail(m));
    assert(activity_detail::default_detail(m));
    assert(full.dom().contains(DetailKey::Model));
    assert(!m.dom().contains(DetailKey::Model));
    assert(!activity_detail::empty_detail(full));
    assert(!activity_detail::default_detail(full));
    assert(activity_detail::lookup(full, DetailKey::Model, Some("one"))); // checks lookup with check_detail_examples in checks::details::stored_detail_limits definition of activity_detail::plan::find
    assert(!activity_detail::lookup(full, DetailKey::Model, None));
    assert(!activity_detail::lookup(full, DetailKey::Runtime, Some("one")));
    assert(activity_detail::lookup(full, DetailKey::Runtime, None));
}

pub fn check_byte() {
    assert(operation::visible_byte(33, true));
    assert(operation::visible_byte(126, true)); // checks visible_byte as byte with check_byte in checks::operations::visible_ascii_and_claims closure of operation::valid_idempotency_key
    assert(!operation::visible_byte(126, false));
    assert(operation::visible_byte(32, false));
    assert(operation::visible_byte(127, false));
    assert(!operation::visible_byte(127, true));
}
}

#[path = "pressure_client.rs"]
mod pressure_client;
#[path = "timestamp_client.rs"]
mod timestamp_client;
include!("access_client.rs");
include!("share_link_input_client.rs");
include!("client_selection.rs");
include!("client_calendar.rs");
include!("client_detail.rs");
include!("client_filters.rs");
include!("client_refusal_messages.rs");
include!("share_projection_client.rs");

mod key_inputs_client;

include!("public_validation_client.rs");

mod content_digest_client;

mod authorization_projection_client;
