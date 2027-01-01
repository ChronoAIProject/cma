use cma_notifications::rules::*;
use cma_notifications::service::{NotificationLink, NotificationLinkWire};
use cma_types::{AgentId, SandboxId};
use cma_notifications::service::{committed_admin_preview, AdminPreview};
use cma_notifications::service::{
    admin_withdrawal_replay, committed_withdrawal, confirmed_withdrawal,
    plan_admin_withdrawal, plan_withdrawal_write, AdminWithdrawal,
    RetainedWithdrawal, RetainedWithdrawalItem,
};
use cma_notifications::service::{
    plan_presentation_completion, plan_presentation_receipt, presentation_claim, presentation_item_id,
    retained_presentation_time, PresentationCompletion, PresentationReceipt,
};
use cma_notifications::service::{
    admin_preview_publication, admin_send_replay, assigned_position, confirm_retained_admin_preview,
    notification_write_admission, plan_admin_preview, plan_admin_publication,
    plan_notification_position, send_continuation,
    send_error, valid_admin_message, AdminAudience, AdminPreviewPlan, AdminPublicationInput,
    RecipientStanding, SendContinuation, SendError, SendObservation, StoreFailure, StoredAdminPreview,
};
use cma_notifications::service::plan_confirmed_preview_recount;
use cma_notifications::service::{
    confirm_admin_preview_write, confirm_admin_send, AdminPreviewPublication, AdminPublication,
    RetainedAdminSend,
};
use cma_notifications::service::{
    admit_send_capacity, authorize_admin_send, confirmed_send_audience, observe_send_commit,
    plan_authorized_admin_preview, send_audit_deadline,
};
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

pub fn check_authorized_admin_preview() {
    let target = AdminAudience::Broadcast;
    let accepted = plan_authorized_admin_preview(true, &target, 20);
    let forbidden = plan_authorized_admin_preview(false, &target, i64::MAX);
    let invalid = plan_authorized_admin_preview(true, &target, i64::MAX);
    let ghost exact = match accepted { Ok(plan) => plan.audience == Audience::Broadcast(20)
        && plan.cutoff == 20 && plan.expires_at_millis == 620000, _ => false };
    assert(exact && forbidden == Err(SendError::Forbidden) && invalid == Err(SendError::Invalid)); // checks authorized_admin_preview_result with notifications::check_authorized_admin_preview in admin_store_admission_preserves_refusal_order_and_limits
}

pub fn check_authorized_admin_send() {
    proof {
        reveal_strlit("x");
        assert(vstd::utf8::encode_utf8("x"@).len() == 1) by(compute);
        assert("x"@[0] == 'x' && !'x'.is_whitespace());
    }
    let target = AdminAudience::Broadcast;
    let key = [33u8];
    proof {
        assert(key@ =~= seq![33u8]);
        assert("x"@ =~= seq!['x']);
        assert(exists|index: int| 0 <= index < "x"@.len()
            && !#[trigger] ("x"@[index]).is_whitespace()) by {
            assert(!("x"@[0]).is_whitespace());
        }
    }
    let accepted = authorize_admin_send(true, &target, &key, "x");
    let forbidden = authorize_admin_send(false, &target, &[], "x");
    let invalid = authorize_admin_send(true, &target, &[], "x");
    assert(accepted == Ok(()) && forbidden == Err(SendError::Forbidden) && invalid == Err(SendError::Invalid)); // checks authorized_admin_send_result with notifications::check_authorized_admin_send in admin_store_admission_preserves_refusal_order_and_limits
}

pub fn check_confirmed_send_audience() {
    let expected = AudienceCount { audience: Audience::Broadcast(20), recipients: 2 };
    let empty = AudienceCount { recipients: 0, ..expected };
    let accepted = confirmed_send_audience(expected, 2);
    let changed = confirmed_send_audience(expected, 0);
    let no_recipients = confirmed_send_audience(empty, 0);
    assert(accepted == Ok(Audience::Broadcast(20)) && changed == Err(SendError::Reconfirm) && no_recipients == Err(SendError::NoRecipients)); // checks confirmed_send_audience_result with notifications::check_confirmed_send_audience in admin_store_admission_preserves_refusal_order_and_limits
}

pub fn check_admitted_send_capacity() {
    let available = admit_send_capacity(99);
    let full = admit_send_capacity(100);
    assert(available is Ok && full == Err(SendError::Capacity)); // checks admitted_send_capacity_result with notifications::check_admitted_send_capacity in admin_store_admission_preserves_refusal_order_and_limits
}

pub fn check_send_audit_deadline(deadline: i64) {
    let accepted = send_audit_deadline(Some(deadline));
    let refused = send_audit_deadline(None);
    assert(accepted == Ok(deadline) && refused == Err(SendError::Invalid)); // checks send_audit_deadline_result with notifications::check_send_audit_deadline in admin_store_admission_preserves_refusal_order_and_limits
}

pub fn check_send_commit_observation(item: u64) {
    let confirmed = observe_send_commit(item, CommitResolution::<u8>::Committed);
    let retry = observe_send_commit(item, CommitResolution::Retry(1u8));
    let unknown = observe_send_commit(item, CommitResolution::Unknown(2u8));
    let failed = observe_send_commit(item, CommitResolution::Failed(3u8));
    assert(confirmed == SendObservation::Committed(item) && retry == SendObservation::ConfirmedRetry && unknown == SendObservation::UnknownCommit && failed == SendObservation::FailedCommit); // checks send_commit_observation_result with notifications::check_send_commit_observation in admin_commit_preserves_the_driver_verdict
}

pub fn check_confirmed_admin_send() {
    proof { reveal_strlit("publication"); reveal_strlit("other"); }
    let input = AdminPublicationInput::<u8> {
        item_id: "publication", position: 1, actor: "admin", key: "command",
        audience: Audience::Direct("recipient"), text: "Message", link: None,
        payload: "request", created_at_millis: 1000,
    };
    let plan = AdminPublication { input, recipient: Some("recipient"),
        item_expires_at_millis: 2_592_001_000, command_expires_at_millis: Some(3_196_801_000) };
    let row = RetainedAdminSend { actor: "admin", key: "command", payload: "request",
        item_id: "publication", recipient: Some("recipient"), recorded_at_millis: 1000,
        expires_at_millis: 3_196_801_000 };
    let confirmed = confirm_admin_send(&plan, Some("publication"), Some(row));
    let wrong_insert = confirm_admin_send(&plan, Some("other"), Some(row));
    let missing_audit = confirm_admin_send(&plan, Some("publication"), None);
    let wrong_recipient = confirm_admin_send(&plan, Some("publication"),
        Some(RetainedAdminSend { recipient: None, ..row }));
    let ghost exact = match confirmed { Ok(id) => id@ == "publication"@, _ => false };
    assert(exact && wrong_insert == Err(SendError::Corrupt) && missing_audit == Err(SendError::Corrupt) && wrong_recipient == Err(SendError::Corrupt)); // checks confirmed_admin_send_result with notifications::check_confirmed_admin_send in admin_send_and_preview_confirm_persisted_outcomes
}

pub fn check_confirmed_admin_preview_write(
    id: String, wrong_count_id: String, missing_id: String, retained_id: &str,
)
    requires id@ == retained_id@, wrong_count_id@ == retained_id@,
{
    let target = AdminAudience::Broadcast;
    let plan = AdminPreviewPlan { target: &target, audience: Audience::Broadcast(30),
        cutoff: 30, expires_at_millis: 630_000 };
    let row = StoredAdminPreview { id: retained_id, administrator: "admin", target: &target,
        cutoff: 30, recipients: 2, expires_at_millis: 630_000 };
    let preview = AdminPreviewPublication { reply: AdminPreview { id, recipients: 2, expires_at: 630 },
        stored_recipients: 2, expires_at_millis: 630_000 };
    let confirmed = confirm_admin_preview_write("admin", plan, preview, Some(row));
    let preview = AdminPreviewPublication {
        reply: AdminPreview { id: wrong_count_id, recipients: 2, expires_at: 630 },
        stored_recipients: 2, expires_at_millis: 630_000 };
    let wrong_count = confirm_admin_preview_write("admin", plan, preview,
        Some(StoredAdminPreview { recipients: 1, ..row }));
    let preview = AdminPreviewPublication {
        reply: AdminPreview { id: missing_id, recipients: 2, expires_at: 630 },
        stored_recipients: 2, expires_at_millis: 630_000 };
    let missing = confirm_admin_preview_write("admin", plan, preview, None);
    let ghost exact = match &confirmed {
        Ok(reply) => reply.id@ == retained_id@ && reply.recipients == 2 && reply.expires_at == 630,
        _ => false,
    };
    assert(exact && wrong_count == Err(SendError::Corrupt) && missing == Err(SendError::Corrupt)); // checks confirmed_admin_preview_write_result with notifications::check_confirmed_admin_preview_write in admin_send_and_preview_confirm_persisted_outcomes
}

pub fn check_withdraw_key_fields() {
    let fields = withdraw_key_fields("ada", "request");
    assert(fields.0@ == "withdraw"@ && fields.1@ == "ada"@ && fields.2@ == "request"@); // checks withdraw_key_fields_result with notifications::check_withdraw_key_fields in withdrawal_uses_one_live_item_and_its_own_command_slot
}

pub fn check_admin_withdrawal_request() {
    proof {
        use vstd::utf8::encode_utf8;
        reveal_strlit("a");
        reveal_strlit("");
        reveal_strlit("first");
        reveal_strlit("inbox_sequence");
        assert("a"@ =~= seq!['a']);
        assert(encode_utf8(seq!['a']).len() == 1) by (compute);
        assert('a' as u32 == 97);
        assert((97u32 & 127) as u8 == b'a') by (bit_vector);
        assert(encode_utf8(seq!['a'])[0] == b'a') by (compute);
        assert(encode_utf8("a"@) =~= seq![b'a']);
        assert(encode_utf8(""@).len() == 0) by (compute);
    }
    let request = AdminWithdrawal { actor: "ada", key: "a", item: "first", now_millis: 55 };
    let bad_key = AdminWithdrawal { key: "", ..request };
    let allocator = AdminWithdrawal { item: "inbox_sequence", ..request };
    let accepted = plan_admin_withdrawal(true, request);
    let forbidden = plan_admin_withdrawal(false, bad_key);
    let invalid = plan_admin_withdrawal(true, bad_key);
    let skipped = plan_admin_withdrawal(true, allocator);
    assert(accepted == Ok(Some(request)) && forbidden == Err(SendError::Forbidden) && invalid == Err(SendError::Invalid) && skipped == Ok(None)); // checks admin_withdrawal_request_result with notifications::check_admin_withdrawal_request in withdrawal_uses_one_live_item_and_its_own_command_slot
}

pub fn check_admin_withdrawal_replay() {
    let request = AdminWithdrawal { actor: "ada", key: "request", item: "first", now_millis: 55 };
    let record = RetainedWithdrawal { kind: "withdraw", actor: "ada", key: "request",
        payload: "first", item: "first", expires_at_millis: 56 };
    let replay = admin_withdrawal_replay(request, Some(record));
    let foreign = admin_withdrawal_replay(AdminWithdrawal { item: "second", ..request }, Some(record));
    let expired = admin_withdrawal_replay(AdminWithdrawal { now_millis: 56, ..request }, Some(record));
    let corrupt = admin_withdrawal_replay(AdminWithdrawal { now_millis: 56, ..request },
        Some(RetainedWithdrawal { kind: "send", ..record }));
    let ghost exact = match replay { Ok(Some(item)) => item@ == "first"@, _ => false };
    assert(exact && foreign == Err(SendError::Conflict) && expired == Ok(None) && corrupt == Err(SendError::Corrupt)); // checks admin_withdrawal_replay_result with notifications::check_admin_withdrawal_replay in withdrawal_uses_one_live_item_and_its_own_command_slot
}

pub fn check_admin_withdrawal_write() {
    let request = AdminWithdrawal { actor: "ada", key: "request", item: "first", now_millis: 55 };
    let item = RetainedWithdrawalItem { id: "first", expires_at_millis: 56, withdrawn: false };
    let accepted = plan_withdrawal_write(request, Some(item));
    let previous = plan_withdrawal_write(request, Some(RetainedWithdrawalItem { withdrawn: true, ..item }));
    let expired = plan_withdrawal_write(AdminWithdrawal { now_millis: 56, ..request }, Some(item));
    let ghost exact = match accepted { Ok(Some(plan)) => plan.item@ == "first"@
        && plan.request == request && plan.mark_withdrawn && plan.replay_expires_at_millis == 3_196_800_055,
        _ => false };
    let ghost retains = match previous { Ok(Some(plan)) => !plan.mark_withdrawn, _ => false };
    assert(exact && retains && expired == Ok(None)); // checks admin_withdrawal_write_result with notifications::check_admin_withdrawal_write in withdrawal_uses_one_live_item_and_its_own_command_slot
}

pub fn check_confirmed_withdrawal() {
    let item = RetainedWithdrawalItem { id: "first", expires_at_millis: 56, withdrawn: true };
    let confirmed = confirmed_withdrawal("first", Some(item));
    let wrong = confirmed_withdrawal("second", Some(item));
    let live = confirmed_withdrawal("first", Some(RetainedWithdrawalItem { withdrawn: false, ..item }));
    let ghost exact = match confirmed { Ok(id) => id@ == "first"@, _ => false };
    assert(exact && wrong == Err(SendError::Corrupt) && live == Err(SendError::Corrupt)); // checks confirmed_withdrawal_result with notifications::check_confirmed_withdrawal in withdrawal_uses_one_live_item_and_its_own_command_slot
}

pub fn check_committed_withdrawal() {
    let confirmed = committed_withdrawal(17, true);
    let uncertain = committed_withdrawal(17, false);
    assert(confirmed == Ok(Some(17)) && uncertain == Err(SendError::Unavailable)); // checks committed_withdrawal_result with notifications::check_committed_withdrawal in withdrawal_uses_one_live_item_and_its_own_command_slot
}

pub fn check_retained_item_audience() {
    let direct = retained_item_audience("direct", Some("ada"), None);
    let broadcast = retained_item_audience("broadcast", None, Some(40));
    let mixed = retained_item_audience("broadcast", Some("ada"), Some(40));
    let wrong_tag = retained_item_audience("unknown", None, Some(40));
    let ghost direct_is_ada = match direct {
        Some(Audience::Direct(subject)) => subject@ == "ada"@,
        _ => false,
    };
    let ghost exact_broadcast = broadcast == Some(Audience::Broadcast(40));
    assert(direct_is_ada && exact_broadcast && mixed is None && wrong_tag is None); // checks retained_item_audience_result with notifications::check_retained_item_audience in presentation_write_is_bound_to_the_visible_item_and_presenter
}

pub fn check_admin_presentation_write() {
    let item = Visibility { audience: Audience::Direct("ada"), withdrawn: false, expires_at: 90 };
    let browser = CredentialClass::PersonBrowser;
    let first = plan_admin_presentation_write(item, "item-1", "item-1", "ada", None, 55, browser);
    let key = plan_admin_presentation_write(item, "item-1", "item-1", "ada", None, 54, CredentialClass::Key);
    let wrong_item = plan_admin_presentation_write(item, "item-1", "wrong", "ada", None, 55, browser);
    let foreign = plan_admin_presentation_write(item, "item-1", "item-1", "ben", None, 55, browser);
    let expired = plan_admin_presentation_write(item, "item-1", "item-1", "ada", None, 90, browser);
    let ghost exact_browser = match &first {
        Some(write) => write.recipient@ == "ada"@ && write.cause@ == "item-1"@
            && write.channel@ == "in_app"@ && write.credential_class@ == "person_browser"@
            && write.first_at_millis == 55 && write.expires_at_millis == 90
            && write.fence_field@ == "presentation_fence"@ && !write.fence_withdrawn
            && write.receipt_upsert && write.receipt_return_after,
        None => false,
    };
    let ghost exact_key = match &key {
        Some(write) => write.credential_class@ == "key"@ && write.first_at_millis == 54,
        None => false,
    };
    assert(exact_browser && exact_key && wrong_item is None && foreign is None && expired is None); // checks admin_presentation_write_result with notifications::check_admin_presentation_write in presentation_write_is_bound_to_the_visible_item_and_presenter
}

pub fn check_committed_presentation() {
    let confirmed = cma_notifications::service::committed_presentation(55, true);
    let uncertain = cma_notifications::service::committed_presentation(55, false);
    assert(confirmed == Ok(Some(55)) && uncertain == Err(SendError::Unavailable)); // checks committed_presentation_result with notifications::check_committed_presentation in presentation_write_is_bound_to_the_visible_item_and_presenter
}

pub fn check_presentation_registration() {
    let subject = 7_u64;
    let direct = Visibility { audience: Audience::Direct("ada"), withdrawn: false, expires_at: 90 };
    let broadcast = Visibility { audience: Audience::Broadcast(40), ..direct };
    let withdrawn = Visibility { withdrawn: true, ..broadcast };
    let direct = presentation_registration(direct, &subject, 55);
    let live = presentation_registration(broadcast, &subject, 89);
    let expired = presentation_registration(broadcast, &subject, 90);
    let withdrawn = presentation_registration(withdrawn, &subject, 55);
    assert(direct is None && live == Some(&subject) && expired is None && withdrawn is None); // checks presentation_registration_result with notifications::check_presentation_registration in presentation_plan_dispatches_observed_steps
}

pub fn check_presentation_completion() {
    let success = plan_presentation_completion::<u8>(Ok(Some(55)));
    let missing = plan_presentation_completion::<u8>(Ok(None));
    let forbidden = plan_presentation_completion::<u8>(Err(StoreFailure::Domain(SendError::Forbidden)));
    let failed = plan_presentation_completion(Err(StoreFailure::Driver(7_u8)));
    let ghost verdicts = forbidden == PresentationCompletion::Abort(Err(SendError::Forbidden))
        && failed == PresentationCompletion::Abort(Err(SendError::Unavailable));
    assert(success == PresentationCompletion::Commit(55) && missing == PresentationCompletion::Abort(Ok(None)) && verdicts); // checks presentation_completion_result with notifications::check_presentation_completion in presentation_plan_dispatches_observed_steps
}

pub fn check_presentation_receipt(first: AdminPresentationWrite, later: AdminPresentationWrite) {
    let ghost expected = later;
    let retained = plan_presentation_receipt(Some(55_i64), first);
    let pending = plan_presentation_receipt::<i64>(None, later);
    let ghost resumes = match &pending {
        PresentationReceipt::Claim(actual) => *actual == expected,
        _ => false,
    };
    let ghost keeps_first = match &retained {
        PresentationReceipt::Retain(at) => *at == 55,
        _ => false,
    };
    assert(keeps_first && resumes); // checks presentation_receipt_result with notifications::check_presentation_receipt in presentation_plan_dispatches_observed_steps
}

pub fn check_presentation_claim() {
    let missing = presentation_claim(0);
    let one = presentation_claim(1);
    let corrupt = presentation_claim(2);
    assert(missing == Ok(false) && one == Ok(true) && corrupt == Err(SendError::Corrupt)); // checks presentation_claim_result with notifications::check_presentation_claim in presentation_plan_dispatches_observed_steps
}

pub fn check_presentation_item_id() {
    let item = presentation_item_id("ntf_example");
    let allocator = presentation_item_id("inbox_sequence");
    let ghost exact = match item { Some(id) => id@ == "ntf_example"@, None => false };
    assert(exact && allocator is None); // checks presentation_item_id_result with notifications::check_presentation_item_id in presentation_plan_dispatches_observed_steps
}

pub fn check_retained_presentation_time() {
    let first = retained_presentation_time(Some(55));
    let missing = retained_presentation_time(None);
    assert(first == Ok(Some(55)) && missing == Err(SendError::Corrupt)); // checks retained_presentation_time_result with notifications::check_retained_presentation_time in presentation_plan_dispatches_observed_steps
}

pub fn check_notification_state_schema() {
    let schema = notification_state_schema();
    let ghost names = schema.read_state@ == "notification_user_state"@
        && schema.receipts@ == "notification_receipts"@;
    let ghost fields = schema.receipt_identity@[0].0@ == "recipient"@
        && schema.receipt_identity@[1].0@ == "cause"@
        && schema.receipt_identity@[2].0@ == "channel"@
        && schema.receipt_identity@[3].0@ == "credential_class"@;
    let ghost directions = schema.receipt_identity@[0].1 == 1 && schema.receipt_identity@[1].1 == 1
        && schema.receipt_identity@[2].1 == 1 && schema.receipt_identity@[3].1 == 1;
    let ghost sparse = schema.sparse_read_marks@[0].0@ == "subject"@
        && schema.sparse_read_marks@[0].1 == 1
        && schema.sparse_read_marks@[1].0@ == "position"@
        && schema.sparse_read_marks@[1].1 == 1;
    assert(names && fields && directions && schema.receipt_identity_unique && sparse); // checks notification_state_schema_result with notifications::check_notification_state_schema in notification_indexes_separate_receipts_by_channel_and_credential_class
}

pub fn check_committed_admin_preview(known: AdminPreview, uncertain: AdminPreview) {
    let ghost expected = known;
    let confirmed = committed_admin_preview(known, true);
    let unresolved = committed_admin_preview(uncertain, false);
    assert(confirmed == Ok(expected) && unresolved == Err(SendError::Unavailable)); // checks committed_admin_preview_result with notifications::check_committed_admin_preview in admin_preview_reply_requires_commit_confirmation
}

pub fn check_confirmed_preview_recount(subject: &str, cutoff: i64) {
    let direct = ConfirmedPreview { administrator: "ada",
        count: AudienceCount { audience: Audience::Direct(subject), recipients: 1 }, expires_at: 40 };
    let broadcast = ConfirmedPreview { administrator: "ada",
        count: AudienceCount { audience: Audience::Broadcast(cutoff), recipients: 7 }, expires_at: 40 };
    let direct = plan_confirmed_preview_recount(direct);
    let broadcast = plan_confirmed_preview_recount(broadcast);
    let ghost fence = match direct.fence_recipient { Some(recipient) => recipient@ == subject@, None => false };
    let ghost subject_matches = match direct.audience { Audience::Direct(recipient) => recipient@ == subject@, _ => false };
    assert(fence && subject_matches && broadcast.audience == Audience::Broadcast(cutoff) && broadcast.fence_recipient is None); // checks confirmed_preview_recount_result with notifications::check_confirmed_preview_recount in admin_recount_preserves_the_confirmed_fence_and_audience
}

pub fn check_preview_recount() {
    let confirmed = AudienceCount { audience: Audience::Broadcast(20), recipients: 7 };
    let empty = AudienceCount { audience: Audience::Broadcast(20), recipients: 0 };
    let matching = evaluate_preview_recount(confirmed, 7);
    let vanished = evaluate_preview_recount(confirmed, 0);
    let changed = evaluate_preview_recount(confirmed, 8);
    let none = evaluate_preview_recount(empty, 0);
    assert(matching == (AdminSend::Insert { audience: Audience::Broadcast(20) }) && vanished is Reconfirm && changed is Reconfirm && none is NoRecipients); // checks preview_recount_result with notifications::check_preview_recount in admin_recount_reconfirms_a_changed_count_before_refusing_an_empty_audience
}

pub fn check_notification_position_allocation() {
    let plan = plan_notification_position();
    let ghost shared_position = plan.row_id@ == "inbox_sequence"@ && plan.position_field@ == "position"@;
    assert(shared_position && plan.increment == 1 && plan.upsert && plan.return_post_image); // checks notification_position_allocation_result with notifications::check_notification_position_allocation in allocator_targets_the_shared_row_and_reads_the_new_position
}

pub fn check_admin_publication() {
    let link = 17u64;
    let input = AdminPublicationInput { item_id: "item", position: 29, actor: "ada", key: "key",
        audience: Audience::Direct("recipient"), text: "message", link: Some(&link),
        payload: "canonical", created_at_millis: 1000 };
    let result = plan_admin_publication(input);
    let replay_overflow = plan_admin_publication(AdminPublicationInput {
        created_at_millis: i64::MAX - 2_592_000_000, ..input });
    let item_overflow = plan_admin_publication(AdminPublicationInput {
        created_at_millis: i64::MAX - 2_592_000_000 + 1, ..input });
    let ghost exact = match result {
        Ok(plan) => plan.input == input && plan.recipient is Some
            && plan.recipient->Some_0@ == "recipient"@
            && plan.item_expires_at_millis == 2_592_001_000
            && plan.command_expires_at_millis == Some(3_196_801_000),
        _ => false,
    };
    let ghost deferred = match replay_overflow {
        Ok(plan) => plan.item_expires_at_millis == i64::MAX && plan.command_expires_at_millis is None,
        _ => false,
    };
    assert(exact && deferred && item_overflow == Err(SendError::Invalid)); // checks admin_publication_result with notifications::check_admin_publication in admin_publication_preserves_fields_and_distinguishes_expiry_failures
}

pub fn check_send_capacity_scan(subject: &str, now: i64) {
    let direct = send_capacity_scan(Audience::Direct(subject), now);
    let broadcast = send_capacity_scan(Audience::Broadcast(30), 42);
    let ghost recipient = match direct.recipient { Some(actual) => actual@ == subject@, None => false };
    let ghost direct_scan = direct.kind@ == "direct"@ && recipient
        && direct.expires_after_millis == now && !direct.withdrawn && direct.limit == 100;
    let ghost broadcast_scan = broadcast.kind@ == "broadcast"@ && broadcast.recipient is None
        && broadcast.expires_after_millis == 42 && !broadcast.withdrawn && broadcast.limit == 100;
    assert(direct_scan && broadcast_scan); // checks send_capacity_scan_result with notifications::check_send_capacity_scan in admin_capacity_scan_uses_the_exact_live_population
}

pub fn check_retained_admin_preview() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); reveal_strlit("new"); reveal_strlit("old"); }
    let target = AdminAudience::Broadcast;
    let row = StoredAdminPreview { id: "new", administrator: "ada", target: &target, cutoff: 20,
        recipients: 7, expires_at_millis: 40_999 };
    let accepted = confirm_retained_admin_preview("ada", "new", AdminTarget::Broadcast, Some(row), 39);
    let old_id = confirm_retained_admin_preview("ada", "old", AdminTarget::Broadcast, Some(row), 39);
    let other = confirm_retained_admin_preview("ben", "new", AdminTarget::Broadcast, Some(row), 39);
    let expired = confirm_retained_admin_preview("ada", "new", AdminTarget::Broadcast, Some(row), 40);
    let corrupt_row = StoredAdminPreview { recipients: -1, ..row };
    let corrupt = confirm_retained_admin_preview("ada", "new", AdminTarget::Broadcast, Some(corrupt_row), 40);
    let old_corrupt = confirm_retained_admin_preview("ada", "old", AdminTarget::Broadcast, Some(corrupt_row), 40);
    let ghost exact = match accepted {
        Ok(preview) => preview.administrator@ == "ada"@
            && preview.count.audience == Audience::Broadcast(20)
            && preview.count.recipients == 7 && preview.expires_at == 40,
        _ => false,
    };
    let ghost refused = old_id == Err(SendError::Reconfirm) && other == Err(SendError::Reconfirm)
        && expired == Err(SendError::Reconfirm) && old_corrupt == Err(SendError::Reconfirm);
    assert(exact && refused && corrupt == Err(SendError::Corrupt)); // checks retained_admin_preview_result with notifications::check_retained_admin_preview in retained_admin_preview_checks_exact_id_and_signed_count
}

pub fn check_admin_preview_plan() {
    let broadcast = AdminAudience::Broadcast;
    let actual = plan_admin_preview(&broadcast, 20);
    let overflow = plan_admin_preview(&broadcast, i64::MAX);
    let ghost exact = match actual {
        Ok(plan) => plan.audience == Audience::Broadcast(20)
            && plan.cutoff == 20 && plan.expires_at_millis == 620000,
        _ => false,
    };
    let ghost refuses_overflow = match overflow { Err(error) => error == SendError::Invalid, _ => false };
    assert(exact && refuses_overflow); // checks admin_preview_plan_result with notifications::check_admin_preview_plan in admin_preview_limits_target_and_time_before_counting
}

pub fn check_admin_preview_publication(id: String, other_id: String) {
    let ghost expected = id@;
    let target = AdminAudience::Broadcast;
    let plan = AdminPreviewPlan { target: &target, audience: Audience::Broadcast(-601),
        cutoff: -601, expires_at_millis: -1000 };
    let actual = admin_preview_publication(id, plan, 7);
    let overflow = admin_preview_publication(other_id, plan, i64::MAX as u64 + 1);
    let ghost exact = match &actual {
        Ok(publication) => publication.reply.id@ == expected && publication.reply.recipients == 7
            && publication.stored_recipients == 7 && publication.reply.expires_at == -1
            && publication.expires_at_millis == -1000,
        _ => false,
    };
    let ghost refuses_overflow = match &overflow { Err(error) => *error == SendError::Corrupt, _ => false };
    assert(exact && refuses_overflow); // checks admin_preview_publication_result with notifications::check_admin_preview_publication in admin_preview_reply_matches_persisted_count_and_expiry
}

pub fn check_notification_write_admission(driver_error: u64) {
    let clear = notification_write_admission::<u64>(Ok(RecipientStanding::Clear));
    let erasing = notification_write_admission::<u64>(Ok(RecipientStanding::Erasing));
    let unavailable = notification_write_admission(Err(driver_error));
    let ghost refused = match erasing { Err(StoreFailure::Domain(error)) => error == SendError::Forbidden, _ => false };
    let ghost retains_driver = match unavailable { Err(StoreFailure::Driver(error)) => error == driver_error, _ => false };
    assert(clear is Ok && refused && retains_driver); // checks notification_write_admission_result with notifications::check_notification_write_admission in write_admission_preserves_account_standing_and_driver_error
}

pub fn check_assigned_position(position: i64) {
    let observed = assigned_position(Some(position));
    let missing = assigned_position(None);
    let first = assigned_position(Some(1));
    assert(observed == Ok(position) && missing == Err(SendError::Corrupt) && first == Ok(1)); // checks assigned_position_result with notifications::check_assigned_position in allocator_receipt_returns_exact_position_or_corrupt
}

pub fn check_admin_send_replay() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); reveal_strlit("key"); reveal_strlit("other"); reveal_strlit("body"); reveal_strlit("changed"); }
    let retained = Some(CommandRecord {
        identity: CommandIdentity { actor: "ada", operation: CommandOperation::Send, key: "key" },
        payload: "body",
        item_id: "item-7",
        expires_at: 40,
    });
    let wrong_actor = admin_send_replay("ben", "key", "changed", retained, 40);
    let wrong_key = admin_send_replay("ada", "other", "body", retained, 39);
    let replay = admin_send_replay("ada", "key", "body", retained, 39);
    let conflict = admin_send_replay("ada", "key", "changed", retained, 39);
    let expired = admin_send_replay("ada", "key", "changed", retained, 40);
    let ghost exact_item = match replay { Ok(Some(id)) => id@ == "item-7"@, _ => false };
    assert(wrong_actor == Err(SendError::Corrupt) && wrong_key == Err(SendError::Corrupt) && exact_item && conflict == Err(SendError::Conflict) && expired == Ok(None)); // checks admin_send_replay_result with notifications::check_admin_send_replay in admin_send_replay_requires_the_exact_slot_before_expiry
}

pub fn check_send_continuation_payload(attempt: usize, item: u64, error: SendError) {
    let stored = send_continuation(attempt, SendObservation::Committed(item));
    let refused = send_continuation::<u64>(attempt, SendObservation::DomainRefusal(error));
    assert(stored == SendContinuation::Complete(item));
    assert(refused == SendContinuation::Refused(error));
}

pub fn check_send_continuation() {
    let retry = send_continuation(3, SendObservation::<u64>::ConfirmedRetry);
    let exhausted = send_continuation(4, SendObservation::<u64>::ConfirmedRetry);
    let unknown = send_continuation(0, SendObservation::<u64>::UnknownCommit);
    let failed_commit = send_continuation(0, SendObservation::<u64>::FailedCommit);
    let failed_body = send_continuation(0, SendObservation::<u64>::FailedBody);
    let domain = send_continuation(1, SendObservation::<u64>::DomainRefusal(SendError::Conflict));
    let committed = send_continuation(4, SendObservation::Committed(7u64));
    let ghost failures = failed_commit == SendContinuation::Refused(SendError::Unavailable)
        && failed_body == SendContinuation::Refused(SendError::Unavailable);
    assert(retry == SendContinuation::Retry(4) && exhausted == SendContinuation::Refused(SendError::Unavailable) && unknown == SendContinuation::Refused(SendError::Unavailable) && failures && domain == SendContinuation::Refused(SendError::Conflict) && committed == SendContinuation::Complete(7)); // checks send_continuation_result with notifications::check_send_continuation in send_continuation_keeps_confirmed_retry_and_commit_separate
}

pub fn check_notification_schema() {
    let schema = notification_schema();
    let ghost names = schema.items@ == "notifications"@ && schema.commands@ == "notification_commands"@;
    let ghost expiry = schema.expiry.0@ == "expires_at"@ && schema.expiry.1 == 1 && schema.expire_after_seconds == 0;
    let ghost inbox = schema.inbox@[0].0@ == "audience.kind"@ && schema.inbox@[0].1 == 1
        && schema.inbox@[1].0@ == "audience.value"@ && schema.inbox@[1].1 == 1
        && schema.inbox@[2].0@ == "position"@ && schema.inbox@[2].1 == -1;
    let ghost reverse = schema.sender.0@ == "sender"@ && schema.sender.1 == 1
        && schema.actor.0@ == "actor"@ && schema.actor.1 == 1
        && schema.recipient.0@ == "recipient"@ && schema.recipient.1 == 1;
    assert(names && expiry && inbox && reverse); // checks notification_schema_result with notifications::check_notification_schema in notification_indexes_bind_exact_collections_and_order
}

pub fn check_audience_storage(subject: &str) {
    let (direct_tag, direct) = audience_storage_fields(Audience::Direct(subject));
    let (broadcast_tag, broadcast) = audience_storage_fields(Audience::Broadcast(20));
    let ghost direct_recipient = match direct { Audience::Direct(id) => id@ == subject@, _ => false };
    let ghost broadcast_cutoff = match broadcast { Audience::Broadcast(cutoff) => cutoff == 20, _ => false };
    assert(direct_tag@ == "direct"@ && direct_recipient && broadcast_tag@ == "broadcast"@ && broadcast_cutoff); // checks audience_storage_result with notifications::check_audience_storage in admin_command_fields_preserve_audience_and_request_identity
}

pub fn check_admin_audience_encoding(recipient: String) {
    let ghost expected = recipient@;
    let direct = AdminAudience::Direct(recipient);
    let broadcast = AdminAudience::Broadcast;
    let (direct_kind, direct_recipient) = direct.wire_parts();
    let (broadcast_kind, broadcast_recipient) = broadcast.wire_parts();
    let ghost keeps_recipient = match direct_recipient { Some(subject) => subject@ == expected, None => false };
    assert(direct_kind@ == "direct"@ && keeps_recipient && broadcast_kind@ == "broadcast"@ && broadcast_recipient is None); // checks encode_admin_audience_result with notifications::check_admin_audience_encoding in admin_audience_wire_preserves_tags_and_rejects_mismatches
}

pub fn check_admin_audience_decoding(recipient: String) {
    proof { reveal_strlit("direct"); reveal_strlit("broadcast"); }
    let ghost expected = recipient@;
    let direct = AdminAudience::from_wire_parts("direct", Some(recipient));
    let broadcast = AdminAudience::from_wire_parts("broadcast", None);
    let missing = AdminAudience::from_wire_parts("direct", None);
    let ghost keeps_recipient = match &direct { Some(AdminAudience::Direct(subject)) => subject@ == expected, _ => false };
    assert(keeps_recipient && broadcast == Some(AdminAudience::Broadcast) && missing is None); // checks decode_admin_audience_result with notifications::check_admin_audience_decoding in admin_audience_wire_preserves_tags_and_rejects_mismatches
}

pub fn check_store_failure(domain_error: SendError) {
    let domain = send_error(StoreFailure::<()>::Domain(domain_error));
    let driver = send_error(StoreFailure::Driver(7u64));
    assert(domain == domain_error && driver == SendError::Unavailable); // checks store_failure_result with notifications::check_store_failure in store_failure_preserves_domain_errors_and_maps_driver_failure
}

pub fn check_admin_target(recipient: String) {
    let ghost expected = recipient@;
    let direct = AdminAudience::Direct(recipient);
    let broadcast = AdminAudience::Broadcast;
    let actual = direct.target();
    let group = broadcast.target();
    let ghost keeps_recipient = match actual { AdminTarget::Direct(subject) => subject@ == expected, _ => false };
    assert(keeps_recipient && group is Broadcast); // checks admin_target_result with notifications::check_admin_target in admin_audience_keeps_the_recipient_and_exact_cutoff
}

pub fn check_admin_audience(recipient: String) {
    let ghost expected = recipient@;
    let direct = AdminAudience::Direct(recipient);
    let broadcast = AdminAudience::Broadcast;
    let actual = direct.at(20);
    let group = broadcast.at(20);
    let ghost keeps_recipient = match actual { Audience::Direct(subject) => subject@ == expected, _ => false };
    assert(keeps_recipient && group == Audience::Broadcast(20)); // checks admin_audience_result with notifications::check_admin_audience in admin_audience_keeps_the_recipient_and_exact_cutoff
}

pub fn check_audience() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); }
    let own = Registration { subject: "ada", first_seen_at: 20 };
    let later = Registration { subject: "ada", first_seen_at: 21 };
    let foreign = Registration { subject: "ben", first_seen_at: 19 };
    let at_cutoff = audience_includes(Audience::Broadcast(20), "ada", Some(own));
    let after_cutoff = audience_includes(Audience::Broadcast(20), "ada", Some(later));
    let foreign_row = audience_includes(Audience::Broadcast(20), "ada", Some(foreign));
    let direct = audience_includes(Audience::Direct("ada"), "ada", None);
    assert(at_cutoff && !after_cutoff && !foreign_row && direct); // checks audience_includes_result with notifications::check_audience in audience_cutoff_checks_the_same_subject
}

pub fn check_visible() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); }
    let live = Visibility { audience: Audience::Direct("ada"), withdrawn: false, expires_at: 40 };
    let withdrawn = Visibility { audience: Audience::Direct("ada"), withdrawn: true, expires_at: 40 };
    let before_expiry = visible(live, "ada", None, 39);
    let at_expiry = visible(live, "ada", None, 40);
    let after_withdrawal = visible(withdrawn, "ada", None, 39);
    let foreign = visible(live, "ben", None, 39);
    assert(before_expiry && !at_expiry && !after_withdrawal && !foreign); // checks visible_result with notifications::check_visible in visibility_stops_at_expiry_or_withdrawal
}

pub fn check_unread() {
    let covered = is_unread(10, 10, false);
    let marked = is_unread(12, 10, true);
    let unmarked = is_unread(11, 10, false);
    assert(!covered && !marked && unmarked); // checks unread_result with notifications::check_unread in either_read_mark_covers_a_notification
}

pub fn check_read_through() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); }
    let first = advance_read_through("ada", 8, InboxWatermark { subject: "ada", position: 10 }, 13);
    let stale = advance_read_through("ada", 10, InboxWatermark { subject: "ada", position: 8 }, 13);
    let future = advance_read_through("ada", 10, InboxWatermark { subject: "ada", position: 14 }, 13);
    let foreign = advance_read_through("ada", 10, InboxWatermark { subject: "ben", position: 12 }, 13);
    assert(first == Some(10) && stale == Some(10) && future is None && foreign is None); // checks advance_read_through_result with notifications::check_read_through in read_all_preserves_later_arrivals
}

pub fn check_presentation() {
    let item = Visibility { audience: Audience::Direct("ada"), withdrawn: false, expires_at: 90 };
    let none = PresentationTimes { browser: None, key: None };
    let key_first = plan_presentation(item, "ada", None, 42, CredentialClass::Key, none);
    let key_only = PresentationTimes { browser: None, key: Some(42) };
    let browser = plan_presentation(item, "ada", None, 55, CredentialClass::PersonBrowser, key_only);
    let both = PresentationTimes { browser: Some(55), key: Some(42) };
    let retried = plan_presentation(item, "ada", None, 80, CredentialClass::PersonBrowser, both);
    let expired = plan_presentation(item, "ada", None, 90, CredentialClass::PersonBrowser, both);
    assert(key_first == (Presentation::Record { class: CredentialClass::Key, at: 42 }) && browser == (Presentation::Record { class: CredentialClass::PersonBrowser, at: 55 }) && retried == Presentation::Retain(55) && expired is Missing); // checks presentation_result with notifications::check_presentation in browser_receipt_survives_an_earlier_key_acknowledgement
}

pub fn check_admin_send() {
    let count = AudienceCount { audience: Audience::Broadcast(20), recipients: 8 };
    let preview = ConfirmedPreview { administrator: "ada", count, expires_at: 30 };
    let target = AdminTarget::Broadcast;
    let forbidden = plan_admin_send(false, "ada", target, count, Some(preview), 29);
    let changed = AudienceCount { audience: Audience::Broadcast(20), recipients: 9 };
    let reconfirm = plan_admin_send(true, "ada", target, changed, Some(preview), 29);
    let expired = plan_admin_send(true, "ada", target, count, Some(preview), 30);
    let foreign_target = plan_admin_send(true, "ada", AdminTarget::Direct("ben"), count, Some(preview), 29);
    let send = plan_admin_send(true, "ada", target, count, Some(preview), 29);
    let ghost broadcasts_once = send == (AdminSend::Insert { audience: Audience::Broadcast(20) });
    assert(forbidden is Forbidden && reconfirm is Reconfirm && expired is Reconfirm && foreign_target is Reconfirm && broadcasts_once); // checks admin_send_result with notifications::check_admin_send in admin_broadcast_requires_current_confirmation
}

pub fn check_preview_audience() {
    proof { reveal_strlit("ada"); reveal_strlit("ben"); }
    let count = AudienceCount { audience: Audience::Broadcast(20), recipients: 8 };
    let preview = ConfirmedPreview { administrator: "ada", count, expires_at: 30 };
    let current = preview_audience("ada", AdminTarget::Broadcast, preview, 29);
    let foreign = preview_audience("ben", AdminTarget::Broadcast, preview, 29);
    let expired = preview_audience("ada", AdminTarget::Broadcast, preview, 30);
    let different = preview_audience("ada", AdminTarget::Direct("ben"), preview, 29);
    assert(current == Some(Audience::Broadcast(20)) && foreign is None && expired is None && different is None); // checks preview_audience_result with notifications::check_preview_audience in preview_counts_only_a_current_matching_audience
}

pub fn check_send_capacity() {
    let fits = has_send_capacity(99);
    let full = has_send_capacity(100);
    let above = has_send_capacity(u64::MAX);
    assert(fits && !full && !above); // checks send_capacity_result with notifications::check_send_capacity in admin_send_capacity_stops_at_the_limit
}

pub fn check_direct_subject() {
    proof {
        reveal_strlit("");
        reveal_strlit("ada");
        assert(vstd::utf8::encode_utf8(""@).len() == 0) by(compute);
        assert(vstd::utf8::encode_utf8("ada"@).len() == 3) by(compute);
    }
    let absent = valid_direct_subject("");
    let subject = valid_direct_subject("ada");
    assert(!absent && subject); // checks direct_subject_result with notifications::check_direct_subject in direct_subject_has_a_utf8_byte_bound
}

pub fn check_admin_audience_validity(owned: String) {
    let ghost length = vstd::utf8::encode_utf8(owned@).len();
    let valid = AdminAudience::Direct(owned).is_valid();
    let broadcast = AdminAudience::Broadcast.is_valid();
    assert(broadcast && valid == (1 <= length <= 255)); // checks valid_admin_audience_result with notifications::check_admin_audience_validity in admin_message_checks_all_three_inputs
}

pub fn check_admin_message() {
    proof {
        reveal_strlit("x");
        reveal_strlit(" ");
        assert(vstd::utf8::encode_utf8("x"@).len() == 1) by(compute);
        assert("x"@[0] == 'x' && !'x'.is_whitespace());
        assert(" "@[0] == ' ' && ' '.is_whitespace());
    }
    let audience = AdminAudience::Broadcast;
    let valid = valid_admin_message(&audience, &[33u8], "x");
    let bad_key = valid_admin_message(&audience, &[], "x");
    let blank = valid_admin_message(&audience, &[33u8], " ");
    assert(valid && !bad_key && !blank); // checks valid_admin_message_result with notifications::check_admin_message in admin_message_checks_all_three_inputs
}

pub fn check_send_key() {
    let valid = valid_send_key(&[33u8, 126u8]);
    let space = valid_send_key(&[32u8]);
    let empty = valid_send_key(&[]);
    assert(valid && !space && !empty); // checks send_key_result with notifications::check_send_key in command_keys_require_bounded_visible_ascii
}

pub fn check_message_text() {
    proof {
        reveal_strlit("x");
        reveal_strlit(" ");
        reveal_strlit("x\0");
        assert(vstd::utf8::encode_utf8("x"@).len() == 1) by(compute);
        assert("x"@[0] == 'x' && !'x'.is_whitespace());
        assert(" "@[0] == ' ' && ' '.is_whitespace());
        assert("x\0"@[1] == '\0');
    }
    let message = valid_message_text("x");
    let blank = valid_message_text(" ");
    let nul = valid_message_text("x\0");
    assert(message && !blank && !nul); // checks message_text_result with notifications::check_message_text in message_text_requires_content_and_bounds_utf8_bytes
}

pub fn check_expiry() {
    let retained = expiry_millis(9, 6);
    let overflow = expiry_millis(i64::MAX, 1);
    assert(retained == Some(15_000) && overflow is None); // checks expiry_millis_result with notifications::check_expiry in expiry_preserves_milliseconds_and_rejects_overflow
}

pub fn check_preview_key_fields(actor: &str) {
    let (kind, exact_actor) = preview_key_fields(actor);
    assert(kind@ == "preview"@ && exact_actor@ == actor@); // checks preview_key_fields_result with notifications::check_preview_key_fields in admin_command_fields_preserve_audience_and_request_identity
}

pub fn check_send_key_fields(actor: &str, key: &str) {
    let (kind, exact_actor, exact_key) = send_key_fields(actor, key);
    assert(kind@ == "send"@ && exact_actor@ == actor@ && exact_key@ == key@); // checks send_key_fields_result with notifications::check_send_key_fields in admin_command_fields_preserve_audience_and_request_identity
}

pub fn check_retained_send(actor: &str, key: &str, payload: &str, item: &str) {
    let record = retained_send(actor, key, payload, item, -1);
    let boundary = retained_send(actor, key, payload, item, -1000);
    let before_boundary = retained_send(actor, key, payload, item, -1001);
    assert(record.identity.actor@ == actor@ && record.identity.key@ == key@ && record.identity.operation is Send && record.payload@ == payload@ && record.item_id@ == item@ && record.expires_at == -1 && boundary.expires_at == -1 && before_boundary.expires_at == -2); // checks retained_send_result with notifications::check_retained_send in retained_send_keeps_exact_fields_and_floors_expiry
}

pub fn check_command_replay() {
    proof { reveal_strlit("original"); reveal_strlit("changed"); }
    let identity = CommandIdentity { actor: "ada", operation: CommandOperation::Send, key: "k1" };
    let record = Some(CommandRecord { identity, payload: "original", item_id: "n7", expires_at: 40 });
    let replay = resolve_command_replay(identity, "original", record, 39);
    let conflict = resolve_command_replay(identity, "changed", record, 39);
    let expired = resolve_command_replay(identity, "original", record, 40);
    let withdraw = CommandIdentity { operation: CommandOperation::Withdraw, ..identity };
    let independent = resolve_command_replay(withdraw, "original", record, 39);
    let ghost original_item = match replay { CommandReplay::Original(item) => item@ == "n7"@, _ => false };
    assert(original_item && conflict is Conflict && expired is Fresh && independent is Fresh); // checks command_replay_result with notifications::check_command_replay in command_replay_returns_original_and_binds_payload
}

pub fn check_event_delivery() {
    let active = CommittedEvent::AgentTurnFinished { agent: "agt_a", position: 7, owner_away: false };
    let unattended = CommittedEvent::AgentTurnFailed { agent: "agt_a", position: 8, owner_away: true };
    let failed = CommittedEvent::SandboxFailed { sandbox: "sbx_b", position: 7 };
    let current = project_committed_event(active, "ada", false);
    let muted = project_committed_event(unattended, "ada", true);
    let agent = project_committed_event(unattended, "ada", false);
    let sandbox = project_committed_event(failed, "ben", false);
    assert(current is None && muted is None && agent is Some && agent->Some_0.event == unattended && agent->Some_0.recipient@ == "ada"@ && sandbox is Some && sandbox->Some_0.event == failed && sandbox->Some_0.recipient@ == "ben"@); // checks event_delivery_result with notifications::check_event_delivery in committed_events_keep_source_identity_and_respect_mutes
}

pub fn check_notification_link_to_wire(agent: String, sandbox: String) {
    let ghost agent_text = agent@;
    let ghost sandbox_text = sandbox@;
    let agent = NotificationLink::Agent(AgentId(agent));
    let sandbox = NotificationLink::Sandbox(SandboxId(sandbox));
    let settings = NotificationLink::PlatformSettings;
    let first = agent.to_wire();
    let second = sandbox.to_wire();
    let third = settings.to_wire();
    let usage = NotificationLink::Usage;
    let fourth = usage.to_wire();
    let ghost exact = match (&first, &second, &third, &fourth) {
        (NotificationLinkWire::Agent(actual_agent), NotificationLinkWire::Sandbox(actual_sandbox), NotificationLinkWire::PlatformSettings, NotificationLinkWire::Usage) =>
            actual_agent@ == agent_text && actual_sandbox@ == sandbox_text,
        _ => false,
    };
    assert(exact); // checks notification_link_to_wire_result with notifications::check_notification_link_to_wire in notification_link_retains_wire_kind_and_identifier
}

pub fn check_notification_link_from_wire(agent: String, sandbox: String) {
    let ghost agent_text = agent@;
    let ghost sandbox_text = sandbox@;
    let first = NotificationLink::from_wire(NotificationLinkWire::Agent(agent));
    let second = NotificationLink::from_wire(NotificationLinkWire::Sandbox(sandbox));
    let third = NotificationLink::from_wire(NotificationLinkWire::PlatformSettings);
    let fourth = NotificationLink::from_wire(NotificationLinkWire::Usage);
    let ghost exact = match (&first, &second, &third, &fourth) {
        (NotificationLink::Agent(actual_agent), NotificationLink::Sandbox(actual_sandbox), NotificationLink::PlatformSettings, NotificationLink::Usage) =>
            actual_agent.0@ == agent_text && actual_sandbox.0@ == sandbox_text,
        _ => false,
    };
    assert(exact); // checks notification_link_from_wire_result with notifications::check_notification_link_from_wire in notification_link_retains_wire_kind_and_identifier
}

pub fn check_notification_schema_requirement(manual: bool, automatic: Option<bool>) {
    let required = notification_schema_requirement(manual, automatic);
    assert(required == if manual { Some(true) } else { automatic }); // checks notification_schema_requirement_result with notifications::check_notification_schema_requirement in notification_schema_uses_either_switch
}

}
