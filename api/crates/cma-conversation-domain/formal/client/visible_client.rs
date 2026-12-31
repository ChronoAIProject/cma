use cma_conversation_domain::fold_custody::{accepts_admitted_assembly, legacy_fold_has_room};
use cma_conversation_domain::read_admission::{
    admits_agent_reader, approval_answer, event_is_visible, held_lineage_is_current, transcript_page_source,
    ApprovalAnswer, ApprovalSender, EventScope, HeldLineage, PageSource, ReaderCapabilities,
};
use cma_conversation_domain::text_chunk::{chunk_ends_message, chunk_is_published, message_has_evidence};

verus! {

pub fn check_agent_reader() {
    let none = ReaderCapabilities { own_sandboxes: false, binding_conversations: false, read_all: false, control_any: false };
    let nobody = admits_agent_reader(none);
    let owner = admits_agent_reader(ReaderCapabilities { own_sandboxes: true, ..none });
    let binding = admits_agent_reader(ReaderCapabilities { binding_conversations: true, ..none });
    let reader = admits_agent_reader(ReaderCapabilities { read_all: true, ..none });
    let operator = admits_agent_reader(ReaderCapabilities { control_any: true, ..none });
    assert(!nobody && owner && binding && reader && operator); // checks agent_reader_rule with check_agent_reader in read_admission::one_capability_opens_an_agent
}

pub fn check_visible_event() {
    let internal = event_is_visible(EventScope::Internal, ResponseAudience::Personal);
    let owner = event_is_visible(EventScope::Owner, ResponseAudience::Personal);
    let private = event_is_visible(EventScope::Owner, ResponseAudience::Binding);
    let tools = event_is_visible(EventScope::Tools, ResponseAudience::Binding);
    let shared_tools = event_is_visible(EventScope::Tools, ResponseAudience::Shared);
    let shared = event_is_visible(EventScope::Everyone, ResponseAudience::Shared);
    assert(!internal && owner && !private && tools && !shared_tools && shared); // checks visible_event_rule with check_visible_event in read_admission::each_audience_sees_its_events
}

pub fn check_approval_answer() {
    let person = approval_answer(ApprovalSender::Person, false);
    let key = approval_answer(ApprovalSender::KnownKey, true);
    let unknown = approval_answer(ApprovalSender::UnknownKey, true);
    let retained = approval_answer(ApprovalSender::Unnamed, true);
    let unnamed = approval_answer(ApprovalSender::Unnamed, false);
    assert(person is Accept && key is CheckKey && unknown is Refuse && retained is Accept && unnamed is Refuse); // checks approval_answer_rule with check_approval_answer in read_admission::an_unnamed_sender_cannot_approve
}

pub fn check_held_lineage() {
    let same = HeldLineage { same_agent: true, same_sandbox: true, same_workspace: true, same_worktree: true };
    let current = held_lineage_is_current(same);
    let agent = held_lineage_is_current(HeldLineage { same_agent: false, ..same });
    let sandbox = held_lineage_is_current(HeldLineage { same_sandbox: false, ..same });
    let workspace = held_lineage_is_current(HeldLineage { same_workspace: false, ..same });
    let worktree = held_lineage_is_current(HeldLineage { same_worktree: false, ..same });
    assert(current && !agent && !sandbox && !workspace && !worktree); // checks held_lineage_rule with check_held_lineage in read_admission::a_replaced_record_ends_the_held_read
}

pub fn check_page_source() {
    let later = transcript_page_source(Some(5), 4);
    let earlier = transcript_page_source(Some(3), 4);
    let head = transcript_page_source(Some(4), 4);
    let open = transcript_page_source(None, 4);
    assert(later is Refuse && earlier == PageSource::Earlier(3) && head is Current && open is Current); // checks page_source_rule with check_page_source in read_admission::a_page_ends_inside_the_log
}

pub fn check_ended_message() {
    let other = chunk_ends_message(1, false);
    let same = chunk_ends_message(1, true);
    let empty = chunk_ends_message(0, false);
    assert(other && !same && !empty); // checks ended_message_rule with check_ended_message in text_chunk::another_identity_ends_the_message
}

pub fn check_message_evidence() {
    let first = message_has_evidence(0, false, true);
    let kept = message_has_evidence(1, true, true);
    let lost = message_has_evidence(1, false, true);
    let bare = message_has_evidence(0, true, false);
    assert(first && kept && !lost && !bare); // checks message_evidence_rule with check_message_evidence in text_chunk::one_bare_chunk_removes_the_evidence
}

pub fn check_published_text() {
    let started = chunk_is_published(0, 1, false, true);
    let continued = chunk_is_published(1, 2, true, false);
    let unchanged = chunk_is_published(1, 1, true, true);
    let late = chunk_is_published(1, 2, false, true);
    let whole = chunk_is_published(0, 1, false, false);
    assert(started && continued && !unchanged && !late && !whole); // checks published_text_rule with check_published_text in text_chunk::text_is_published_from_its_start
}

pub fn check_legacy_room() {
    let last = legacy_fold_has_room(10_127);
    let full = legacy_fold_has_room(10_128);
    assert(last && !full); // checks legacy_room_rule with check_legacy_room in fold_custody::an_unsegmented_log_is_bounded
}

pub fn check_admitted_assembly() {
    let free = accepts_admitted_assembly(None);
    let own = accepts_admitted_assembly(Some(true));
    let foreign = accepts_admitted_assembly(Some(false));
    assert(free && own && !foreign); // checks admitted_assembly_rule with check_admitted_assembly in fold_custody::a_session_keeps_its_policy
}

}
