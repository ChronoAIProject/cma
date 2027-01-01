use cma_core_store::create_rollback::create_allocation_dispatch::rules::{
    checkpoint_write_one_answer,
    checkpoint_write_rule,
};
use cma_core_store::create_rollback::create_allocation_dispatch::rules::{
    allocation_identity_matches, allocation_marker_forms, cold_allocation_name_matches, cold_dispatch_identity,
    provider_journal_record_matches, provider_journal_slot, provider_post_identity_matches, provider_post_read,
    journaled_marker, provider_live_authority, provider_receipt_authority, cold_allocation_target,
    AllocationIdentity, ColdDispatch, ColdDispatchContext, ColdDispatchRefusal, JournalSlot,
    ProviderPostIdentity, ReceiptEquality, provider_receipt_update, provider_receipt_write,
    provider_receipt_matches, ProviderReceiptObservation, ProviderReceiptWrite,
    provider_post_replay, provider_send_update, send_acknowledgement, send_phase_is_open,
    ProviderPostReplay, ProviderSendObservation,
    claim_cleanup_update, cleanup_claim_uid_matches, fenced_post_custody_matches, fenced_post_phase_is_open, fenced_post_runtime, FencedPostCustody,
    retained_checkpoint_cleanup, checkpoint_write, CheckpointPost, CheckpointWrite,
};
use cma_operation_runner::fenced_timeout::{OperationResource, ProviderObjectVersion, QuiescenceTarget};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {
    pub fn linked_cold_allocation_name(sandbox: &[u8], allocation: &[u8], expected: &[u8], foreign: &[u8])
        requires sandbox@ == seq![97u8],
            expected@ == seq![115u8, 98u8, 120u8, 45u8, 97u8],
            foreign@ == seq![115u8, 98u8, 120u8, 45u8, 98u8],
    {
        let candidate = cold_allocation_name_matches(sandbox, allocation);
        let correct = cold_allocation_name_matches(sandbox, expected);
        let wrong = cold_allocation_name_matches(sandbox, foreign);
        assert forall |i: int| 0 <= i < 1 implies #[trigger] sandbox@[i] == expected@[i + 4] by {
            assert(i == 0);
        }
        assert(sandbox@[0] != foreign@[4]);
        assert(wrong ==> sandbox@[0] == foreign@[4]);
        let ghost exact = correct && !wrong && (candidate ==> allocation@.len() == sandbox@.len() + 4);
        assert(exact); // checks cold_allocation_name_result with create_allocation_dispatch_client::linked_cold_allocation_name in create_allocation_dispatch::cold_allocation_names_require_exact_sandbox_identity
    }

    pub fn only_an_unclaimed_allocation_is_cold(
        name: String, claimed_name: String, controlled_name: String, claim: ProviderObjectVersion, controller: ProviderObjectVersion,
        workspace: String, agent: String, runtime: String, boot: String, home: String,
    ) {
        let ghost named = name@;
        let target = QuiescenceTarget::Allocation { allocation_id: name, claim: None, controller: None };
        let claimed = QuiescenceTarget::Allocation { allocation_id: claimed_name, claim: Some(claim), controller: None };
        let controlled = QuiescenceTarget::Allocation { allocation_id: controlled_name, claim: None, controller: Some(controller) };
        let retained = QuiescenceTarget::RetainedRuntime { runtime_id: runtime, boot_id: boot, home_identity: home };
        let sandbox = OperationResource::Sandbox;
        let own = cold_allocation_target(&sandbox, &target);
        let of_workspace = cold_allocation_target(&OperationResource::Workspace(workspace), &target);
        let of_agent = cold_allocation_target(&OperationResource::Agent(agent), &target);
        let has_claim = cold_allocation_target(&sandbox, &claimed);
        let has_controller = cold_allocation_target(&sandbox, &controlled);
        let is_running = cold_allocation_target(&sandbox, &retained);
        let ghost exact = own is Some && own->0@ == named && of_workspace is None && of_agent is None
            && has_claim is None && has_controller is None && is_running is None;
        assert(exact); // checks cold_allocation_target_rule with create_allocation_dispatch_client::only_an_unclaimed_allocation_is_cold in create_allocation_dispatch::only_an_unclaimed_allocation_of_the_sandbox_is_cold
    }

    pub fn linked_cold_dispatch_identity(sandbox: &str, name: String, workspace: String, origin: u64, fence: u64, generation: u64)
        requires sandbox.spec_bytes() == seq![97u8],
            encode_utf8(name@) == seq![115u8, 98u8, 120u8, 45u8, 97u8],
    {
        let ghost named = name@;
        let target = QuiescenceTarget::Allocation { allocation_id: name, claim: None, controller: None };
        proof { reveal_strlit("op"); }
        assert forall |i: int| 0 <= i < 1 implies #[trigger] sandbox.spec_bytes()[i] == encode_utf8(named)[i + 4] by {
            assert(i == 0);
        }
        let own = OperationResource::Sandbox;
        let other = OperationResource::Workspace(workspace);
        let result = cold_dispatch_identity(ColdDispatchContext {
            sandbox_id: sandbox, operation_id: "op", originating_fence: origin, write_fence: fence,
            runtime_generation: generation, kind: MajorOpKind::ProvisionSandbox,
            resource: &own, target: &target,
        });
        let accepted = cold_dispatch_identity(ColdDispatchContext {
            sandbox_id: sandbox, operation_id: "op", originating_fence: 2, write_fence: 3,
            runtime_generation: 4, kind: MajorOpKind::ProvisionSandbox,
            resource: &own, target: &target,
        });
        let refused = cold_dispatch_identity(ColdDispatchContext {
            sandbox_id: sandbox, operation_id: "op", originating_fence: u64::MAX, write_fence: u64::MAX,
            runtime_generation: u64::MAX, kind: MajorOpKind::ProvisionSandbox,
            resource: &own, target: &target,
        });
        let of_workspace = cold_dispatch_identity(ColdDispatchContext {
            sandbox_id: sandbox, operation_id: "op", originating_fence: 2, write_fence: 3,
            runtime_generation: 4, kind: MajorOpKind::ProvisionSandbox,
            resource: &other, target: &target,
        });
        let ghost exact = (match result {
            Ok(dispatch) => dispatch.bson_origin_fence as int == origin as int
                && dispatch.bson_runtime_generation as int == generation as int
                && dispatch.operation_id@ == "op"@,
            Err(ColdDispatchRefusal::Invalid) => origin == 0 || origin > fence || generation == 0,
            Err(ColdDispatchRefusal::OriginFence) => origin > i64::MAX as u64,
            Err(ColdDispatchRefusal::RuntimeGeneration) => origin <= i64::MAX as u64 && generation > i64::MAX as u64,
        }) && (accepted matches Ok(dispatch) && dispatch.bson_origin_fence == 2
            && dispatch.bson_runtime_generation == 4 && dispatch.sandbox_id@ == sandbox@
            && dispatch.operation_id@ == "op"@ && dispatch.allocation_id@ == named
            && dispatch.originating_fence == 2 && dispatch.runtime_generation == 4)
            && (refused matches Err(ColdDispatchRefusal::OriginFence))
            && (of_workspace matches Err(ColdDispatchRefusal::Invalid));
        assert(exact); // checks cold_dispatch_identity_rule with create_allocation_dispatch_client::linked_cold_dispatch_identity in create_allocation_dispatch::create_dispatch_markers_retain_origin_and_bson_width
    }

    pub fn linked_journaled_marker(dispatch: ColdDispatch<'_>) {
        let result = journaled_marker(dispatch);
        let example = journaled_marker(ColdDispatch {
            sandbox_id: "a", allocation_id: "sbx-a", operation_id: "create-a",
            originating_fence: 2, runtime_generation: 4, bson_origin_fence: 2, bson_runtime_generation: 4,
        });
        let ghost exact = result.dispatch == dispatch
            && (&result.version matches Some(version) && version.field@ == "provider_post_version"@ && version.value == 1)
            && example.dispatch.bson_origin_fence == 2 && example.dispatch.bson_runtime_generation == 4;
        assert(exact); // checks journaled_marker_rule with create_allocation_dispatch_client::linked_journaled_marker in create_allocation_dispatch::create_dispatch_markers_retain_origin_and_bson_width
    }

    pub fn linked_allocation_marker_forms(dispatch: ColdDispatch<'_>) {
        let result = allocation_marker_forms(dispatch);
        let example = allocation_marker_forms(ColdDispatch {
            sandbox_id: "a", allocation_id: "sbx-a", operation_id: "create-a",
            originating_fence: 2, runtime_generation: 4, bson_origin_fence: 2, bson_runtime_generation: 4,
        });
        let ghost exact = result@[0].dispatch == dispatch && result@[0].version is None
            && result@[1].dispatch == dispatch
            && (result@[1].version matches Some(version) && version.field@ == "provider_post_version"@ && version.value == 1)
            && example@[0].dispatch.bson_origin_fence == 2 && example@[1].dispatch.bson_runtime_generation == 4;
        assert(exact); // checks allocation_marker_forms_rule with create_allocation_dispatch_client::linked_allocation_marker_forms in create_allocation_dispatch::create_dispatch_markers_retain_origin_and_bson_width
    }

    pub fn linked_provider_live_authority(dispatch: ColdDispatch<'_>, phase: OpExecPhase) {
        let live = provider_live_authority(phase, dispatch);
        let example = provider_live_authority(OpExecPhase::FencingRollback, ColdDispatch {
            sandbox_id: "sbx-original", allocation_id: "sbx-sbx-original", operation_id: "create-a",
            originating_fence: 6, runtime_generation: 7, bson_origin_fence: 6, bson_runtime_generation: 7,
        });
        let ghost exact = live.phase == phase && live.require_live_lease && live.marker.dispatch == dispatch
            && live.status@ == "provisioning"@ && live.marker_path@ == "$op_create_allocation_dispatch"@
            && (&live.marker.version matches Some(version) && version.field@ == "provider_post_version"@ && version.value == 1)
            && example.phase is FencingRollback && example.marker.dispatch.bson_origin_fence == 6
            && example.marker.dispatch.bson_runtime_generation == 7;
        assert(exact); // checks provider_live_authority_rule with create_allocation_dispatch_client::linked_provider_live_authority in create_allocation_dispatch::live_authority_retains_current_phase_and_original_dispatch
    }

    pub fn linked_provider_receipt_authority(dispatch: ColdDispatch<'_>) {
        let receipt = provider_receipt_authority(dispatch);
        let example = provider_receipt_authority(ColdDispatch {
            sandbox_id: "sbx-original", allocation_id: "sbx-sbx-original", operation_id: "create-a",
            originating_fence: 6, runtime_generation: 7, bson_origin_fence: 6, bson_runtime_generation: 7,
        });
        let ghost exact = receipt.sandbox_path@ == "_id"@ && receipt.sandbox_id@ == dispatch.sandbox_id@
            && (receipt.terms@[0] matches ReceiptEquality::Status { path, value }
                && path@ == "$status"@ && value@ == "provisioning"@)
            && (receipt.terms@[1] matches ReceiptEquality::Marker { path, marker }
                && path@ == "$op_create_allocation_dispatch"@ && marker.dispatch == dispatch
                && (marker.version matches Some(version) && version.field@ == "provider_post_version"@ && version.value == 1))
            && (receipt.terms@[2] matches ReceiptEquality::Operation { path, id }
                && path@ == "$op_lease.op_id"@ && id@ == dispatch.operation_id@)
            && example.sandbox_id@ == "sbx-original"@
            && (example.terms@[2] matches ReceiptEquality::Operation { id, .. } && id@ == "create-a"@);
        assert(exact); // checks provider_receipt_authority_rule with create_allocation_dispatch_client::linked_provider_receipt_authority in create_allocation_dispatch::receipt_authority_keeps_the_original_sandbox_and_operation
    }

    pub fn linked_allocation_identity_match(expected: &AllocationIdentity<'_>, actual: &AllocationIdentity<'_>) {
        let agrees = allocation_identity_matches(expected, actual);
        let original = AllocationIdentity {
            sandbox_id: "a", allocation_id: "sbx-a", operation_id: "op", originating_fence: 2, runtime_generation: 4,
        };
        let replacement = AllocationIdentity {
            sandbox_id: "a", allocation_id: "sbx-a", operation_id: "op", originating_fence: 2, runtime_generation: 5,
        };
        let same = allocation_identity_matches(&original, &original);
        let different = allocation_identity_matches(&original, &replacement);
        let ghost exact = same && !different
            && (agrees ==> expected.operation_id@ == actual.operation_id@
                && expected.originating_fence == actual.originating_fence
                && expected.runtime_generation == actual.runtime_generation);
        assert(exact); // checks allocation_identity_match_rule with create_allocation_dispatch_client::linked_allocation_identity_match in create_allocation_dispatch::provider_journal_record_requires_original_allocation_and_resource
    }


    pub fn linked_provider_post_identity(original: &ProviderPostIdentity<'_>, observed: ProviderPostIdentity<'_>) {
        let ghost view = observed;
        let exact = provider_post_identity_matches(original, Some(observed));
        let absent = provider_post_identity_matches(original, None);
        let prior = ProviderPostIdentity {
            allocation: AllocationIdentity { sandbox_id: "b", allocation_id: "sbx-b", operation_id: "op",
                originating_fence: 6, runtime_generation: 7 },
            scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "prior",
        };
        let changed = ProviderPostIdentity {
            allocation: AllocationIdentity { sandbox_id: "b", allocation_id: "sbx-b", operation_id: "op",
                originating_fence: 6, runtime_generation: 7 },
            scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "changed",
        };
        let mismatch = provider_post_identity_matches(&prior, Some(changed));
        let ghost equals = original.allocation.sandbox_id@ == view.allocation.sandbox_id@
            && original.allocation.allocation_id@ == view.allocation.allocation_id@
            && original.allocation.operation_id@ == view.allocation.operation_id@
            && original.allocation.originating_fence == view.allocation.originating_fence
            && original.allocation.runtime_generation == view.allocation.runtime_generation
            && (original.scope@, original.namespace@, original.is_claim, original.name@, original.request_digest@)
                == (view.scope@, view.namespace@, view.is_claim, view.name@, view.request_digest@);
        assert(exact == equals && absent && !mismatch); // checks provider_post_identity_rule with create_allocation_dispatch_client::linked_provider_post_identity in create_allocation_dispatch::provider_post_replay_requires_the_whole_request
    }

    pub fn linked_provider_post_read(runtime: &str, claim: bool, input: Option<Option<&str>>) {
        let plan = provider_post_read(claim, input);
        let no_check = provider_post_read(false, None);
        let runtime_absent = provider_post_read(true, Some(None));
        let exact_runtime = provider_post_read(true, Some(Some(runtime)));
        let ghost exact = no_check.entry@ == "sandbox"@ && no_check.projection@ == "op_create_provider_posts.sandbox"@
            && no_check.runtime is None && no_check.include_field == 1
            && runtime_absent.entry@ == "claim"@ && runtime_absent.projection@ == "op_create_provider_posts.claim"@
            && (&runtime_absent.runtime matches Some(guard) && guard.expected is None)
            && (&exact_runtime.runtime matches Some(guard)
                && guard.path@ == "$record.runtime.runtime_id"@ && guard.expected == Some(runtime))
            && plan.claim == claim && plan.post_root@ == "op_create_provider_posts"@
            && plan.include_field == 1 && plan.max_seconds == 2
            && match input {
                None => plan.runtime is None,
                Some(expected) => &plan.runtime matches Some(guard) && guard.expected == expected,
            };
        assert(exact); // checks provider_post_read_rule with create_allocation_dispatch_client::linked_provider_post_read in create_allocation_dispatch::provider_post_read_preserves_the_runtime_guard
    }

    pub fn linked_provider_journal_slot(slot: JournalSlot<u64>) {
        let invalid = provider_journal_slot::<u64>(JournalSlot::NonDocument);
        assert(invalid == Err(())); // checks provider_journal_slot_rule with create_allocation_dispatch_client::linked_provider_journal_slot in create_allocation_dispatch::provider_journal_slot_distinguishes_absent_and_malformed_evidence
        let absent = provider_journal_slot::<u64>(JournalSlot::Missing);
        assert(absent == Ok(None));
        let present = provider_journal_slot(JournalSlot::Document(17u64));
        assert(present == Ok(Some(17u64)));
        let ghost original = slot;
        let actual = provider_journal_slot(slot);
        proof {
            match original {
                JournalSlot::Missing => assert(actual == Ok(None)),
                JournalSlot::NonDocument => assert(actual == Err(())),
                JournalSlot::Document(value) => assert(actual == Ok(Some(value))),
            }
        }
    }

    pub fn linked_provider_journal_record(
        expected: &AllocationIdentity, actual: &AllocationIdentity,
        requested_claim: bool, stored_claim: bool, refused: bool, object: Option<&u64>,
    ) {
        let held = AllocationIdentity {
            sandbox_id: "sandbox", allocation_id: "sbx-sandbox", operation_id: "create",
            originating_fence: 4, runtime_generation: 7,
        };
        let wrong_resource = provider_journal_record_matches::<u64>(&held, &held, true, false, false, None);
        assert(!wrong_resource);
        let uid = 9u64;
        let competing_outcomes = provider_journal_record_matches(&held, &held, true, true, true, Some(&uid));
        assert(!competing_outcomes);
        let original = provider_journal_record_matches(&held, &held, true, true, false, Some(&uid));
        assert(original); // checks provider_journal_record_rule with create_allocation_dispatch_client::linked_provider_journal_record in create_allocation_dispatch::provider_journal_record_requires_original_allocation_and_resource
        let accepted = provider_journal_record_matches(expected, actual, requested_claim, stored_claim, refused, object);
        if accepted {
            assert(expected.sandbox_id@ == actual.sandbox_id@);
            assert(expected.allocation_id@ == actual.allocation_id@);
            assert(expected.operation_id@ == actual.operation_id@);
            assert(expected.originating_fence == actual.originating_fence);
            assert(expected.runtime_generation == actual.runtime_generation);
            assert(requested_claim == stored_claim && !(refused && object.is_some()));
        }
    }

    pub fn linked_provider_receipt_update(post: &u64, claim: bool, observed: Option<&u64>) {
        let update = provider_receipt_update(claim, post, observed);
        let refusal = provider_receipt_update::<u64, u64>(true, &3, None);
        let applied = provider_receipt_update(false, &4, Some(&8u64));
        let ghost exact = update.post == post && update.observed == observed
            && (claim ==> update.post_path@ == "$op_create_provider_posts.claim.post"@)
            && (!claim ==> update.post_path@ == "$op_create_provider_posts.sandbox.post"@)
            && refusal.post_path@ == "$op_create_provider_posts.claim.post"@
            && refusal.other_outcome@ == "op_create_provider_posts.claim.object"@
            && refusal.target@ == "op_create_provider_posts.claim.refused"@
            && refusal.observed is None
            && applied.post_path@ == "$op_create_provider_posts.sandbox.post"@
            && applied.other_outcome@ == "op_create_provider_posts.sandbox.refused"@
            && applied.target@ == "op_create_provider_posts.sandbox.object"@
            && applied.observed == Some(&8u64);
        assert(exact); // checks provider_receipt_update_rule with create_allocation_dispatch_client::linked_provider_receipt_update in create_allocation_dispatch::provider_receipt_update_keeps_both_outcomes_exclusive
    }

    pub fn linked_provider_receipt_write(modified: u64, uid: Option<&str>) {
        let result = provider_receipt_write(modified, uid);
        let applied = provider_receipt_write(1, None);
        let absent = provider_receipt_write(0, Some("uid-a"));
        let extra = provider_receipt_write(2, None);
        let ghost exact = (result is Applied) == (modified == 1)
            && (result matches ProviderReceiptWrite::ReadExisting { expected_uid } ==> expected_uid == uid)
            && applied is Applied
            && (absent matches ProviderReceiptWrite::ReadExisting { expected_uid } && expected_uid == Some("uid-a"))
            && (extra matches ProviderReceiptWrite::ReadExisting { expected_uid } && expected_uid is None);
        assert(exact); // checks provider_receipt_write_rule with create_allocation_dispatch_client::linked_provider_receipt_write in create_allocation_dispatch::provider_receipt_replay_uses_original_observation
    }

    pub fn linked_provider_receipt_matches(uid: &str, stored: Option<ProviderReceiptObservation<'_>>) {
        let ghost original = stored;
        let same = provider_receipt_matches(Some(uid), stored);
        let refused = provider_receipt_matches(None, Some(ProviderReceiptObservation { refused: true, object: None }));
        let missing = provider_receipt_matches(None, None);
        let object = provider_receipt_matches(Some("a"), Some(ProviderReceiptObservation {
            refused: false, object: Some("a"),
        }));
        let foreign = provider_receipt_matches(Some("a"), Some(ProviderReceiptObservation {
            refused: false, object: Some("b"),
        }));
        let ghost exact = same == (original is Some && original->0.object is Some
            && original->0.object->0@ == uid@) && refused && !missing && object && !foreign;
        assert(exact); // checks provider_receipt_matches_rule with create_allocation_dispatch_client::linked_provider_receipt_matches in create_allocation_dispatch::provider_receipt_replay_uses_original_observation
    }

    pub fn linked_provider_send_phase(phase: OpExecPhase) {
        let open = send_phase_is_open(phase);
        let executing = send_phase_is_open(OpExecPhase::Executing);
        let rollback = send_phase_is_open(OpExecPhase::FencingRollback);
        assert(open == (phase is Executing) && executing && !rollback); // checks provider_send_phase_rule with create_allocation_dispatch_client::linked_provider_send_phase in create_allocation_dispatch::send_right_is_closed_during_rollback
    }

    pub fn linked_provider_send_update(post: &u8, tick_ms: i64) {
        let claim = provider_send_update(true, post, tick_ms);
        let sandbox = provider_send_update(false, &8u8, 1000);
        let ghost exact = claim.post == post && sandbox.post == &8u8
            && (claim.slot@, claim.entry@) == ("op_create_provider_posts.claim"@, "claim"@)
            && (sandbox.slot@, sandbox.entry@) == ("op_create_provider_posts.sandbox"@, "sandbox"@)
            && (claim.journal_field@, claim.journal_path@) == ("op_create_provider_posts"@, "$op_create_provider_posts"@)
            && claim.journal_field@ == sandbox.journal_field@ && claim.journal_path@ == sandbox.journal_path@
            && (claim.missing_type@, claim.object_type@) == ("missing"@, "object"@)
            && claim.missing_type@ == sandbox.missing_type@ && claim.object_type@ == sandbox.object_type@
            && (claim.server_time@, claim.deadline_path@, claim.lease_expiry_path@) ==
                ("$$NOW"@, "$op_lease.deadline_at_ms"@, "$op_lease.lease_until_ms"@)
            && claim.server_time@ == sandbox.server_time@ && claim.deadline_path@ == sandbox.deadline_path@
            && claim.lease_expiry_path@ == sandbox.lease_expiry_path@
            && claim.strict_before@ == "$lt"@ && sandbox.strict_before@ == "$lt"@
            && claim.renewal_tick_ms == tick_ms && sandbox.renewal_tick_ms == 1000;
        assert(exact); // checks provider_send_update_rule with create_allocation_dispatch_client::linked_provider_send_update in create_allocation_dispatch::provider_send_keeps_the_original_post_and_lease_paths
    }

    pub fn linked_provider_send_ack(modified: u64, matched: u64) {
        let next = send_acknowledgement(modified, matched);
        let send = send_acknowledgement(1, 1);
        let renew = send_acknowledgement(0, 1);
        let replay = send_acknowledgement(2, 2);
        let ghost exact = (next is Send) == (modified == 1)
            && (next is RenewLease) == (modified != 1 && matched == 1)
            && (next is ReadExistingPost) == (modified != 1 && matched != 1)
            && send is Send && renew is RenewLease && replay is ReadExistingPost;
        assert(exact); // checks provider_send_ack_rule with create_allocation_dispatch_client::linked_provider_send_ack in create_allocation_dispatch::send_acknowledgement_preserves_exact_write_counts
    }

    pub fn linked_provider_post_replay(object: Option<u64>) {
        let observed = provider_post_replay(Some(ProviderSendObservation { refused: false, object }));
        let refused = provider_post_replay(Some(ProviderSendObservation::<u64> { refused: true, object: None }));
        let absent = provider_post_replay::<u64>(None);
        let pending = provider_post_replay(Some(ProviderSendObservation::<u64> { refused: false, object: None }));
        let ghost exact = (observed matches ProviderPostReplay::Observe { object: value } && value == object)
            && refused is Refused && absent is Closed
            && (pending matches ProviderPostReplay::Observe { object: None });
        assert(exact); // checks provider_post_replay_rule with create_allocation_dispatch_client::linked_provider_post_replay in create_allocation_dispatch::provider_replay_preserves_stored_outcomes
    }

    pub fn linked_fenced_post_phase(phase: OpExecPhase) {
        let open = fenced_post_phase_is_open(phase);
        let fenced = fenced_post_phase_is_open(OpExecPhase::FencingRollback);
        let executing = fenced_post_phase_is_open(OpExecPhase::Executing);
        assert(open == (phase is FencingRollback) && fenced && !executing); // checks fenced_post_phase_rule with create_allocation_dispatch_client::linked_fenced_post_phase in create_allocation_dispatch::fenced_post_requires_rollback_phase
    }

    pub fn linked_fenced_post_custody(current: &FencedPostCustody<'_>, request: &FencedPostCustody<'_>) {
        let exact = fenced_post_custody_matches(current, request);
        let admitted = FencedPostCustody {
            allocation: AllocationIdentity {
                sandbox_id: "sbx-a", allocation_id: "sbx-sbx-a", operation_id: "create-a",
                originating_fence: 6, runtime_generation: 7,
            },
            owner_member: "member-b", owner_epoch: 4, write_fence: 9,
        };
        let stale = FencedPostCustody {
            allocation: AllocationIdentity {
                sandbox_id: "sbx-a", allocation_id: "sbx-sbx-a", operation_id: "create-a",
                originating_fence: 6, runtime_generation: 7,
            },
            owner_member: "member-b", owner_epoch: 4, write_fence: 8,
        };
        let same = fenced_post_custody_matches(&admitted, &admitted);
        let predecessor = fenced_post_custody_matches(&admitted, &stale);
        let ghost matches = current.allocation.sandbox_id@ == request.allocation.sandbox_id@
            && current.allocation.allocation_id@ == request.allocation.allocation_id@
            && current.allocation.operation_id@ == request.allocation.operation_id@
            && current.allocation.originating_fence == request.allocation.originating_fence
            && current.allocation.runtime_generation == request.allocation.runtime_generation
            && current.owner_member@ == request.owner_member@
            && current.owner_epoch == request.owner_epoch && current.write_fence == request.write_fence;
        assert(exact == matches && same && !predecessor); // checks fenced_post_custody_rule with create_allocation_dispatch_client::linked_fenced_post_custody in create_allocation_dispatch::fenced_post_requires_the_current_rollback_custody
    }

    pub fn linked_fenced_post_runtime(expected_key: &str, request_key: &str, original: &Option<u64>) {
        let observed = fenced_post_runtime(expected_key, request_key, original);
        let absent: Option<u64> = None;
        let held = fenced_post_runtime("action-a", "action-a", &absent);
        let other = fenced_post_runtime("action-a", "action-b", original);
        let ghost exact = (observed is Some) == (expected_key@ == request_key@)
            && (observed is Some ==> observed->0 == original)
            && held == Some(&absent) && other == None;
        assert(exact); // checks fenced_post_runtime_rule with create_allocation_dispatch_client::linked_fenced_post_runtime in create_allocation_dispatch::fenced_post_keeps_the_original_runtime_for_the_exact_action
    }

    pub fn linked_cleanup_claim_uid(object_uid: &str, cleanup_uid: Option<&str>) {
        proof { reveal_strlit("object-a"); reveal_strlit("object-b"); }
        let same = cleanup_claim_uid_matches("object-a", Some("object-a"));
        let foreign = cleanup_claim_uid_matches("object-a", Some("object-b"));
        let absent = cleanup_claim_uid_matches("object-a", None);
        let observed = cleanup_claim_uid_matches(object_uid, cleanup_uid);
        let ghost expected = cleanup_uid matches Some(uid) && uid@ == object_uid@;
        assert(same && !foreign && !absent && observed == expected); // checks cleanup_claim_uid_rule with create_allocation_dispatch_client::linked_cleanup_claim_uid in create_allocation_dispatch::claim_cleanup_keeps_original_post_and_receipt
    }

    pub fn linked_retained_checkpoint_cleanup(
        expected: &CheckpointPost<'_>,
        found: CheckpointPost<'_>,
        previous: &Option<u8>,
        uid: &str,
        version: &str,
        other_version: &str,
    )
        requires version@ != other_version@,
    {
        let ghost observed = found;
        let selected = retained_checkpoint_cleanup(expected, Some((found, previous)));
        let missing = retained_checkpoint_cleanup::<u8>(expected, None);
        let present = CheckpointPost {
            post: ProviderPostIdentity {
                allocation: AllocationIdentity { sandbox_id: "sandbox", allocation_id: "allocation",
                    operation_id: "operation", originating_fence: 7, runtime_generation: 12 },
                scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "digest",
            },
            object: Some((uid, version)),
            refused: false,
        };
        let wrong_version = CheckpointPost {
            post: ProviderPostIdentity {
                allocation: AllocationIdentity { sandbox_id: "sandbox", allocation_id: "allocation",
                    operation_id: "operation", originating_fence: 7, runtime_generation: 12 },
                scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "digest",
            },
            object: Some((uid, other_version)),
            refused: false,
        };
        let stale = retained_checkpoint_cleanup(&present, Some((wrong_version, previous)));
        let original = CheckpointPost {
            post: ProviderPostIdentity {
                allocation: AllocationIdentity { sandbox_id: "sandbox", allocation_id: "allocation",
                    operation_id: "operation", originating_fence: 7, runtime_generation: 12 },
                scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "digest",
            },
            object: Some((uid, version)),
            refused: false,
        };
        let fixture = Some(73u8);
        let accepted = retained_checkpoint_cleanup(&present, Some((original, &fixture)));
        let ghost old = &expected.post;
        let ghost new = &observed.post;
        let ghost same_post = old.allocation.sandbox_id@ == new.allocation.sandbox_id@
            && old.allocation.allocation_id@ == new.allocation.allocation_id@
            && old.allocation.operation_id@ == new.allocation.operation_id@
            && old.allocation.originating_fence == new.allocation.originating_fence
            && old.allocation.runtime_generation == new.allocation.runtime_generation
            && old.scope@ == new.scope@ && old.namespace@ == new.namespace@
            && old.is_claim == new.is_claim && old.name@ == new.name@
            && old.request_digest@ == new.request_digest@;
        let ghost same_object = match (expected.object, observed.object) {
            (None, None) => true,
            (Some((uid, version)), Some((found_uid, found_version))) =>
                uid@ == found_uid@ && version@ == found_version@,
            _ => false,
        };
        let ghost chosen = if same_post && same_object && expected.refused == observed.refused {
            Some(previous)
        } else {
            None
        };
        assert(selected == chosen && missing is None && stale is None && accepted == Some(&fixture)); // checks retained_checkpoint_cleanup_rule with create_allocation_dispatch_client::linked_retained_checkpoint_cleanup in create_allocation_dispatch::checkpoint_readback_requires_the_original_post_object_and_refusal
    }

    pub fn linked_claim_cleanup_update(post: &u8, object: &u32, previous: &Option<u64>, replacement: &u64) {
        let update = claim_cleanup_update(post, object, previous, replacement);
        let absent_receipt = None::<u64>;
        let prior_receipt = Some(12u64);
        let initial = claim_cleanup_update(post, object, &absent_receipt, &24u64);
        let repeat = claim_cleanup_update(post, object, &prior_receipt, &24u64);
        let ghost exact = update.post == post && update.object == object
            && update.previous == previous && update.replacement == replacement
            && update.post_path@ == "$op_create_provider_posts.claim.post"@
            && update.object_path@ == "$op_create_provider_posts.claim.object"@
            && update.cleanup_path@ == "$op_create_provider_posts.claim.claim_cleanup"@
            && update.replacement_field@ == "op_create_provider_posts.claim.claim_cleanup"@
            && *initial.previous is None && *repeat.previous == Some(12u64) && *repeat.replacement == 24;
        assert(exact); // checks claim_cleanup_update_rule with create_allocation_dispatch_client::linked_claim_cleanup_update in create_allocation_dispatch::claim_cleanup_keeps_original_post_and_receipt
    }

    pub fn linked_checkpoint_write(object: u64, uid: &str, claim_uid: Option<&str>, found: Option<u8>, prior: Option<u8>) {
        proof { reveal_strlit("claim-a"); reveal_strlit("claim-b"); assert("claim-a"@[6] != "claim-b"@[6]); }
        let expected = CheckpointPost {
            post: ProviderPostIdentity {
                allocation: AllocationIdentity { sandbox_id: "sandbox", allocation_id: "allocation",
                    operation_id: "operation", originating_fence: 7, runtime_generation: 12 },
                scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "digest",
            },
            object: Some(("claim-a", "5")),
            refused: false,
        };
        let same_record = CheckpointPost {
            post: ProviderPostIdentity {
                allocation: AllocationIdentity { sandbox_id: "sandbox", allocation_id: "allocation",
                    operation_id: "operation", originating_fence: 7, runtime_generation: 12 },
                scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "digest",
            },
            object: Some(("claim-a", "5")),
            refused: false,
        };
        let other_record = CheckpointPost {
            post: ProviderPostIdentity {
                allocation: AllocationIdentity { sandbox_id: "sandbox", allocation_id: "allocation",
                    operation_id: "operation", originating_fence: 7, runtime_generation: 12 },
                scope: "scope", namespace: "namespace", is_claim: true, name: "claim", request_digest: "digest",
            },
            object: Some(("claim-b", "5")),
            refused: false,
        };
        let compare_cleanup = |found: &Option<u8>, prior: &Option<u8>| -> (same: bool)
            ensures same == (*found == *prior), { *found == *prior };
        assert(compare_cleanup.ensures((&found, &prior), found == prior));
        let write = checkpoint_write(&expected, Some((same_record, &found)), &prior,
            compare_cleanup, Some((object, uid)), claim_uid);
        let changed = checkpoint_write(&expected, Some((other_record, &prior)), &prior,
            |_found: &Option<u8>, _prior: &Option<u8>| -> (same: bool) requires false, { true },
            Some((object, uid)), claim_uid);
        let gone = checkpoint_write(&expected, None::<(CheckpointPost<'_>, &Option<u8>)>, &prior,
            |_found: &Option<u8>, _prior: &Option<u8>| -> (same: bool) requires false, { true },
            Some((object, uid)), claim_uid);
        let ghost names_object = claim_uid matches Some(claimed) && claimed@ == uid@;
        let ghost exact = changed is Superseded && gone is Superseded
            && (if found != prior { write is Superseded } else if names_object { write == CheckpointWrite::Write(object) } else { write is Invalid });
        assert(exact); // checks checkpoint_write_rule with create_allocation_dispatch_client::linked_checkpoint_write in create_allocation_dispatch::a_checkpoint_reports_a_changed_record_before_a_foreign_claim
    }

proof fn checkpoint_write_has_unique_result<'a, C, O, F: FnOnce(&'a Option<C>, &'a Option<C>) -> bool>(
    expected: &CheckpointPost<'_>,
    observed: Option<(CheckpointPost<'_>, &'a Option<C>)>,
    prior: &'a Option<C>,
    same_cleanup: F,
    object: Option<(O, &str)>,
    claim_uid: Option<&str>,
    one: CheckpointWrite<O>,
    other: CheckpointWrite<O>,
)
    requires
        checkpoint_write_one_answer(expected, observed, prior, same_cleanup),
        checkpoint_write_rule(expected, observed, prior, same_cleanup, object, claim_uid, one),
        checkpoint_write_rule(expected, observed, prior, same_cleanup, object, claim_uid, other),
    ensures
        one == other,
{
}

}
