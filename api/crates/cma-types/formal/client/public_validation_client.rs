use cma_types::activity::checked::{time_error, validate_with_bounds};

verus! {

pub fn check_activity_validation() {
    let query = ActivityQuery {
        actor: Some(SubjectId(" x".to_owned())),
        action: None, result: None, channel: None, recorded_from: None, recorded_before: None,
        exclude_successful_reads: true, requests_only: true, limit: 0, cursor: None,
    };
    let r = validate_with_bounds(&query, Err(TimeRefusal::Order));
    proof { reveal_strlit(" x"); }
    assert(match r { Err(CoreError::InvalidRequest(m)) => m@ == "request history requires one exact actor"@, _ => false }); // checks activity_query_validation with check_activity_validation in checks::activity::actor_limit_cursor_time_precedence
}

pub fn check_time_error() {
    let r = time_error(TimeRefusal::Order);
    assert(match r { CoreError::InvalidRequest(m) => m@ == "activity start must precede its end"@, _ => false }); // checks activity_time_error with check_time_error in checks::activity::fractional_bounds
    let r = time_error(TimeRefusal::Format);
    assert(match r { CoreError::InvalidRequest(m) => m@ == "activity time must be RFC 3339"@, _ => false });
}

pub fn check_directory_validation() {
    let query = DirectoryQuery {
        page: PageRequest { limit: 201, cursor: Some("".to_owned()) },
        text: Some("\u{2003}".to_owned()),
    };
    let r = query.validate();
    assert(match r { Err(CoreError::InvalidRequest(m)) => m@ == "page limit must be between 1 and 200"@, _ => false }); // checks directory_query_validation with check_directory_validation in checks::basics::page_then_cursor_then_search
}

pub fn check_credential_validation() {
    let context = CredentialContext {
        issuer: "issuer".to_owned(), subject: SubjectId("s".to_owned()), credential_id: "\u{2003}".to_owned(),
    };
    let r = context.validate();
    proof { reveal_strlit("\u{2003}"); }
    assert forall |i: int| 0 <= i < context.credential_id@.len() implies (#[trigger] context.credential_id@[i]).is_whitespace() by {}
    assert(r == Err(MembershipError::InvalidEvidence)); // checks credential_validation with check_credential_validation in checks::access::credentials::credential_text_fields_are_checked_independently
}

pub fn check_ordinary_subject() {
    let actor = ResourceActor::Trigger { subject: SubjectId("p".to_owned()), launch_id: LaunchId("l".to_owned()) };
    let r = actor.ordinary_subject();
    assert(r.is_none()); // checks ordinary_subject_spec with check_ordinary_subject in checks::access::actor_and_owner_forms
}

pub fn check_utf8_byte_count() {
    let result = byte_len("é");
    proof {
        reveal_strlit("é");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        assert("é"@.drop_first() =~= Seq::<char>::empty());
    }
    assert(result == 2); // checks utf8_byte_count with check_utf8_byte_count in checks::basics::page_then_cursor_then_search
}

pub fn check_text_nonblank() {
    let r = nonblank("\u{2003}");
    proof { reveal_strlit("\u{2003}"); }
    assert(!r); // checks has_non_whitespace with check_text_nonblank in checks::access::credentials::credential_text_fields_are_checked_independently
}

pub fn check_text_trimmed() {
    let r = trimmed("x\u{a0}");
    proof { reveal_strlit("x\u{a0}"); }
    assert(!r); // checks no_edge_whitespace with check_text_trimmed in checks::activity::actor_limit_cursor_time_precedence
}

pub fn check_text_control() {
    let r = contains_control("a\u{80}b");
    proof { reveal_strlit("a\u{80}b"); }
    assert("a\u{80}b"@[1] == '\u{80}');
    assert(r); // checks has_control with check_text_control in checks::activity::actor_limit_cursor_time_precedence
}

pub fn check_trimmed_length(text: &str)
    requires text@.len() > 0, text@[0].is_whitespace(),
{
    let result = trimmed_byte_len(text);
    assert(result < vstd::utf8::encode_utf8(text@).len()); // checks trimmed_length with check_trimmed_length in checks::access::shares::audience_and_link_limits
}

pub fn check_id_projection() {
    let id = SubjectId("x ".to_owned());
    let r = id_facts(&id);
    proof { reveal_strlit("x "); }
    assert(r.trimmed < r.bytes@.len()); // checks id_projection with check_id_projection in checks::access::shares::audience_and_link_limits
}

pub fn check_collected_ids(ids: &[SubjectId]) {
    let r = collect_id_facts(ids);
    assert(r@.len() == ids@.len()); // checks projected_ids with check_collected_ids in checks::access::shares::bounded_link_inputs::first_excess_recipient_refuses_share_link
}

pub fn check_audience_projection() {
    let audience = AgentShareAudience::Organization { organization_id: SubjectId("o".to_owned()) };
    let r = audience_facts(&audience);
    assert(r.0 is Organization && r.1@.len() == 1); // checks audience_facts_projection with check_audience_projection in checks::access::shares::audience_and_link_limits
}

pub fn check_audience_validation() {
    let audience = AgentShareAudience::Users { subjects: Vec::new() };
    let result = audience.validate();
    assert(!result); // checks share_audience_valid with check_audience_validation in checks::access::shares::audience_and_link_limits
}

pub fn check_link_validation() {
    let link = AgentShareLink {
        audience: AgentShareAudience::Users { subjects: Vec::new() },
        token_sha256: String::new(),
        accepted_subjects: Vec::new(),
    };
    let result = link.validate();
    assert(!result); // checks share_link_valid with check_link_validation in checks::access::shares::audience_and_link_limits
}

pub fn check_share_validation(share: &ResourceShare)
    requires share.revision == 0,
{
    let r = share.validate();
    assert(!r); // checks resource_share_validation with check_share_validation in checks::access::shares::share_validation
}

pub fn check_share_grant(share: &ResourceShare)
    requires share.revision == 0,
{
    let r = grant(share);
    assert(!r.valid && r.link == share.link.is_some() && r.revoked == share.revoked_at.is_some()); // checks share_grant with check_share_grant in checks::access::shares::grant_projection::exact_share_facts_reach_interaction_safety
}

pub fn check_interaction_safety(share: &ResourceShare, scope: &ResourceScope, current: &[ResourceShare])
    requires share.revision == 0,
{
    let r = share.require_safe_interaction(scope, current);
    assert(r == Err(AccessError::NotFound)); // checks safe_interaction_result with check_interaction_safety in checks::access::shares::grant_projection::exact_share_facts_reach_interaction_safety
}

}
