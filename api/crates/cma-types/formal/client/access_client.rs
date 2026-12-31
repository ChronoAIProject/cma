use cma_types::paging::{DirectoryError, PageError};
use cma_types::Capability::*;

verus! {
pub fn check_empty_grants(q: Capability) {
    let empty = Authorization::none();
    assert(authz::granted_set(&empty) == Set::<Capability>::empty()); // checks grants_nothing with check_empty_grants in checks::basics::capabilities_are_ordered_and_independent
    assert(!authz::granted_set(&empty).contains(q));
}

// Check each mask position independently from the implementation's table.
pub fn check_grant_bit(item: Capability) {
    let bit = authz::grant_bit(item);
    assert(bit == match item { // checks bit_for with check_grant_bit in checks::basics::capabilities_are_ordered_and_independent
        CreateSandbox => 1u32, UseOwnSandboxes => 2, DeleteOwnSandbox => 4,
        ManageOwnProfiles => 8, ManageOwnBots => 16, PublishTriggers => 32,
        LaunchTriggers => 64, ReadAllSandboxes => 128, ControlAnySandbox => 256,
        ReadRuntimeInventory => 512, ReadEventLog => 1024, ReadActivityLog => 2048,
        ReadUserDirectory => 4096, ConfigurePlatform => 8192, ManageGatewayRecords => 16384,
        ManageProviderBindings => 32768, UseBindingConversations => 65536,
    });
}

#[verifier::bit_vector]
proof fn one_bit(bit: u32)
    requires bit == 1 || bit == 2 || bit == 4 || bit == 8 || bit == 16 || bit == 32
        || bit == 64 || bit == 128 || bit == 256 || bit == 512 || bit == 1024
        || bit == 2048 || bit == 4096 || bit == 8192 || bit == 16384
        || bit == 32768 || bit == 65536,
    ensures bit > 0, bit <= 65536, (bit & (sub(bit, 1u32))) == 0,
{
}

#[verifier::bit_vector]
proof fn insert_bit(mask: u32, bit: u32, q: u32)
    requires bit > 0, bit <= 65536, (bit & sub(bit, 1u32)) == 0,
             q > 0, (q & sub(q, 1u32)) == 0,
    ensures (((mask | bit) & q) != 0) == (q == bit || (mask & q) != 0),
            mask < 131072 ==> (mask | bit) < 131072,
{
}

// This step holds for any prefix and any next grant, including a duplicate.
pub fn check_grants(mask: u32, item: Capability, q: Capability) {
    let next = authz::grants(mask, item);
    let before = authz::granted(mask, q);
    let after = authz::granted(next, q);
    proof {
        let bit = authz::bit_for(item);
        let query = authz::bit_for(q);
        one_bit(bit);
        one_bit(query);
        insert_bit(mask, bit, query);
        assert((bit == query) == (item == q));
    }
    assert(before == ((mask & authz::bit_for(q)) != 0));
    assert(after == (item == q || before));
    assert(mask < 131072 ==> next < 131072);
    let ghost bit = authz::bit_for(item);
    assert((((mask | bit) ^ mask) == (bit & !mask))) by(bit_vector);
    assert((next ^ mask) == (bit & !mask)); // checks added with check_grants in checks::basics::capabilities_are_ordered_and_independent
}

// A trace records the accumulator before the first item and after each
// real grant step. At every length, all unused bits are still clear.
pub proof fn grant_trace(items: Seq<Capability>, masks: Seq<u32>, q: Capability)
    requires masks.len() == items.len() + 1, masks[0] == 0,
        forall |i: int| 0 <= i < items.len() ==>
            authz::added(masks[i], #[trigger] items[i], masks[i+1]),
    ensures authz::in_mask(masks.last(), q) == items.contains(q),
            masks.last() < 131072,
    decreases items.len(),
{
    let query = authz::bit_for(q);
    if items.len() == 0 {
        assert((0u32 & query) == 0) by(bit_vector);
    } else {
        let i = items.len() - 1;
        let bit = authz::bit_for(items[i]);
        one_bit(bit);
        one_bit(query);
        grant_trace(items.drop_last(), masks.drop_last(), q);
        assert(masks[i] == masks.drop_last().last());
        assert(authz::added(masks[i], items[i], masks.last()));
        insert_bit(masks[i], bit, query);
        assert((bit == query) == (items[i] == q));
        if items.contains(q) {
            let j = choose |j: int| 0 <= j < items.len() && items[j] == q;
            if j < i { assert(items.drop_last()[j] == q); }
        }
        if items.drop_last().contains(q) {
            let j = choose |j: int| 0 <= j < i && items.drop_last()[j] == q;
            assert(items[j] == q);
        }
        assert(items.contains(q) == (items.drop_last().contains(q) || items[i] == q));
    }
}

pub fn check_granted(mask: u32) {
    let first = authz::granted(mask, CreateSandbox);
    let last = authz::granted(mask, UseBindingConversations);
    assert(first == ((mask & 1u32) != 0)); // checks in_mask with check_granted in checks::basics::capabilities_are_ordered_and_independent
    assert(last == ((mask & 65536u32) != 0));
}

pub fn check_permissions(caps: &[Capability], q: Capability) {
    let allowed = authz::allows(caps, q);
    assert(allowed == caps@.contains(q)); // checks permitted as authorized with check_permissions in checks::basics::capabilities_are_ordered_and_independent
    assert(authz::authorized(caps@.to_set(), q, allowed));
    let result = authz::require(caps, q);
    assert((result == Ok(())) == caps@.contains(q)); // checks required with check_permissions in checks::basics::capabilities_are_ordered_and_independent
    assert((result == Err(CoreError::Forbidden)) == !caps@.contains(q));
    let two = [UseBindingConversations, CreateSandbox];
    let third = authz::require(&two, ReadEventLog);
    assert(third == Err(CoreError::Forbidden));
}

pub proof fn permission_boundaries() {
    assert(authz::grants_nothing(Set::empty()));
    assert(!authz::permitted(&[], CreateSandbox));
    assert(authz::added(0, CreateSandbox, 1)) by(compute);
    assert(authz::added(1, UseBindingConversations, 65537)) by(compute);
    assert(authz::added(65537, CreateSandbox, 65537)) by(compute);
    assert(authz::in_mask(65537, CreateSandbox)) by(compute);
    assert(authz::in_mask(65537, UseBindingConversations)) by(compute);
    assert(!authz::in_mask(65537, ReadEventLog)) by(compute);
    let two = &[UseBindingConversations, CreateSandbox];
    assert(authz::permitted(two, CreateSandbox));
    assert(authz::required(two, UseBindingConversations, Ok(())));
    assert(authz::required(two, ReadEventLog, Err(CoreError::Forbidden)));
    assert(!authz::required(two, ReadEventLog, Ok(())));
}

pub fn check_page_request(n: u32, cursor: Option<&[u8]>) {
    let result = paging::page(n, cursor);
    let ghost in_range = 1 <= n <= 200;
    let ghost empty = cursor.is_some() && cursor->Some_0@.len() == 0;
    assert((result == Err(PageError::Limit)) == !in_range); // checks page_result with check_page_request in checks::basics::page_then_cursor_then_search
    assert((result == Err(PageError::Cursor)) == (in_range && empty));
    assert((result == Ok((n, cursor))) == (in_range && !empty));
}

pub fn check_directory(n: u32, cursor: Option<&[u8]>, text: Option<(usize, usize)>) {
    let result = paging::directory(n, cursor, text);
    if n == 0 || n > 200 {
        assert(result == Err(DirectoryError::Page(PageError::Limit))); // checks directory_result with check_directory in checks::basics::page_then_cursor_then_search
    } else if cursor.is_some() && cursor.unwrap().is_empty() {
        assert(result == Err(DirectoryError::Page(PageError::Cursor)));
    } else {
        let ghost ok = text.is_none() || ((text->Some_0).0 <= 128 && (text->Some_0).1 > 0);
        assert((result == Ok(())) == ok);
        assert((result == Err(DirectoryError::Text)) == !ok);
    }
}

pub proof fn paging_boundaries() {
    let c: Option<&[u8]> = Some(&[32u8]);
    assert(paging::page_result(0, Some(&[]), Err(PageError::Limit)));
    assert(paging::page_result(1, None, Ok((1, None))));
    assert(paging::page_result(200, c, Ok((200, c))));
    assert(!paging::page_result(200, c, Ok((200, None))));
    assert(paging::page_result(201, c, Err(PageError::Limit)));
    assert(paging::page_result(1, Some(&[]), Err(PageError::Cursor)));
    assert(paging::directory_result(0, Some(&[]), Some((0, 0)), Err(DirectoryError::Page(PageError::Limit))));
    assert(paging::directory_result(1, Some(&[]), Some((0, 0)), Err(DirectoryError::Page(PageError::Cursor))));
    assert(paging::directory_result(1, None, Some((1, 0)), Err(DirectoryError::Text)));
    assert(paging::directory_result(1, None, Some((128, 1)), Ok(())));
    assert(paging::directory_result(200, c, Some((129, 128)), Err(DirectoryError::Text)));
}
}

verus! {
pub fn check_evidence(a: usize, b: usize, c: usize) {
    let result = evidence(a, b, c);
    assert((result == Err(MembershipError::InvalidEvidence)) == (a == 0 || b == 0 || c == 0)); // checks evidence_result with check_evidence in checks::access::credentials::context_scope_and_error_variants
    assert((result == Ok(())) == (a > 0 && b > 0 && c > 0));
}

pub fn check_ordinary(kind: ActorKind, n: usize, d: Option<Delegation>) {
    let allowed = ordinary(kind, n, d);
    let ghost invalid = d.is_some() && ((d->Some_0).bytes == 0 || (d->Some_0).bytes > 256
        || (d->Some_0).trimmed != (d->Some_0).bytes || (d->Some_0).controls);
    assert(allowed == (n != 0 && match kind { // checks ordinary_result with check_ordinary in checks::access::actor_and_owner_forms
        ActorKind::Api => !invalid, ActorKind::Human => true, _ => false,
    }));
}

pub proof fn attribution_boundaries() {
    assert(evidence_result(1, 1, 1, Ok(())));
    assert(evidence_result(0, 1, 1, Err(MembershipError::InvalidEvidence)));
    assert(evidence_result(1, 0, 1, Err(MembershipError::InvalidEvidence)));
    assert(evidence_result(1, 1, 0, Err(MembershipError::InvalidEvidence)));
    assert(ordinary_result(ActorKind::Human, 1, None, true));
    assert(ordinary_result(ActorKind::Human, 0, None, false));
    assert(ordinary_result(ActorKind::Trigger, 1, None, false));
    assert(ordinary_result(ActorKind::Channel, 1, None, false));
    assert(ordinary_result(ActorKind::Api, 1, None, true));
    let d = Delegation { bytes: 256, trimmed: 256, controls: false };
    assert(ordinary_result(ActorKind::Api, 1, Some(d), true));
    assert(ordinary_result(ActorKind::Api, 1, Some(Delegation { bytes: 257, trimmed: 257, ..d }), false));
    assert(ordinary_result(ActorKind::Api, 1, Some(Delegation { bytes: 1, trimmed: 1, ..d }), true));
    assert(ordinary_result(ActorKind::Api, 1, Some(Delegation { bytes: 0, trimmed: 0, ..d }), false));
    assert(ordinary_result(ActorKind::Api, 1, Some(Delegation { trimmed: 255, ..d }), false));
    assert(ordinary_result(ActorKind::Api, 1, Some(Delegation { controls: true, ..d }), false));
}

pub fn check_share(s: ShareFacts) {
    let ghost recipient = match s.link_valid {
        None => s.target_trimmed != 0 && s.mode != ShareMode::ViewWrite,
        Some(ok) => ok && s.agent && s.mode != ShareMode::OrgRoles && s.target_bytes == 0,
    };
    let ghost dates = match (s.created, s.revoked) {
        (Some(_), None) => true,
        (Some(a), Some(Some(b))) => b >= a,
        _ => false,
    };
    let ghost issuer = match (s.person, s.issuer) {
        (Some(x), Some(y)) => x@ == y@,
        _ => false,
    };
    let answer = valid_share(s);
    assert(answer == (s.id_trimmed != 0 && s.owner_trimmed != 0 && s.selector_trimmed != 0 // checks share_rule with check_share in checks::access::shares::share_validation
        && issuer && recipient && dates && 0 < s.revision < 9223372036854775808));
}

pub proof fn share_boundaries() {
    let base = ShareFacts {
        id_trimmed: 1, person: Some("p"), owner_trimmed: 1, issuer: Some("p"),
        agent: true, selector_trimmed: 1, target_bytes: 1, target_trimmed: 1,
        mode: ShareMode::OrgRoles, link_valid: None, revision: 1, created: Some(0), revoked: None,
    };
    assert(share_rule(base));
    assert(!share_rule(ShareFacts { revision: 0, ..base }));
    assert(share_rule(ShareFacts { revision: 9223372036854775807, ..base }));
    assert(!share_rule(ShareFacts { revision: 9223372036854775808, ..base }));
    assert(share_rule(ShareFacts { created: Some(1), revoked: Some(Some(1)), ..base }));
    assert(!share_rule(ShareFacts { created: Some(1), revoked: Some(Some(0)), ..base }));
    assert(!share_rule(ShareFacts { revoked: Some(None), ..base }));
    assert(!share_rule(ShareFacts { created: None, ..base }));
    assert("p"@ != "q"@);
    assert(!share_rule(ShareFacts { issuer: Some("q"), ..base }));
    assert(!share_rule(ShareFacts { person: None, ..base }));
    let link = ShareFacts { link_valid: Some(true), target_bytes: 0, target_trimmed: 0,
        mode: ShareMode::ViewWrite, ..base };
    assert(share_rule(link));
    assert(!share_rule(ShareFacts { mode: ShareMode::OrgRoles, ..link }));
    assert(!share_rule(ShareFacts { agent: false, ..link }));
    assert(!share_rule(ShareFacts { link_valid: Some(false), ..link }));
    assert(!share_rule(ShareFacts { target_bytes: 1, ..link }));
}

pub fn check_interaction(c: Grant, scope: ScopeFacts, grants: &[Grant]) {
    let ghost owner = |a: Option<&str>, b: Option<&str>| a.is_some() == b.is_some()
        && (a.is_some() ==> (a->Some_0)@ == (b->Some_0)@);
    let ghost found = c.valid && scope.covers && owner(c.owner, scope.owner);
    let ghost needs_grant = !c.link && c.mode != ShareMode::View && c.sandbox.is_none()
        && scope.isolation == SharingIsolation::Unproved;
    let ghost supported = exists |i: int| 0 <= i < grants@.len() && {
        let g = #[trigger] grants@[i];
        g.valid && g.sandbox.is_some() && (g.sandbox->Some_0)@ == scope.sandbox@
            && owner(c.owner, g.owner) && g.target@ == c.target@
            && !g.revoked && g.mode == ShareMode::OrgRoles
    };
    let result = safe(c, scope, grants);
    assert((result == Err(SafetyError::NotFound)) == !found); // checks safety_rule with check_interaction in checks::access::shares::interaction::interaction_requires_matching_evidence
    assert((result == Ok(())) == (found && (!needs_grant || supported)));
    assert((result == Err(SafetyError::UnsafeInteractiveShare)) == (found && needs_grant && !supported));
}

pub proof fn interaction_boundaries() {
    let c = Grant { valid: true, owner: Some("p"), sandbox: None, target: "org",
        mode: ShareMode::OrgRoles, link: false, revoked: false };
    let scope = ScopeFacts { owner: Some("p"), sandbox: "s", covers: true,
        isolation: SharingIsolation::Unproved };
    let isolated = ScopeFacts { isolation: SharingIsolation::IndependentlyIsolated, ..scope };
    let good = Grant { sandbox: Some("s"), ..c };
    let gone = Grant { revoked: true, ..good };
    let denied = Err(SafetyError::UnsafeInteractiveShare);
    let missing = Err(SafetyError::NotFound);
    assert(safety_rule(c, scope, seq![], denied));
    assert(seq![good][0] == good);
    assert(seq![gone, c, good][2] == good);
    assert(supports(c, "s", good));
    assert(safety_rule(c, scope, seq![good], Ok(())));
    assert(safety_rule(c, scope, seq![gone], denied));
    assert(safety_rule(Grant { revoked: true, ..c }, scope, seq![gone, c, good], Ok(())));
    assert(safety_rule(Grant { revoked: true, ..c }, scope, seq![gone], denied));
    assert(safety_rule(c, isolated, seq![], Ok(())));
    assert(safety_rule(good, scope, seq![], Ok(())));
    assert(safety_rule(Grant { link: true, ..c }, scope, seq![], Ok(())));
    assert(safety_rule(Grant { mode: ShareMode::View, ..c }, scope, seq![], Ok(())));
    assert(safety_rule(Grant { valid: false, mode: ShareMode::View, ..c }, isolated, seq![good], missing));
    assert(safety_rule(Grant { link: true, ..c }, ScopeFacts { covers: false, ..isolated }, seq![good], missing));
    assert("p"@ != "q"@);
    assert(safety_rule(good, ScopeFacts { owner: Some("q"), ..isolated }, seq![good], missing));
}
}

verus! {
pub fn check_bytes(a: &[u8], b: &[u8]) {
    let equal = same_id(a, b);
    assert(equal == (a@.len() == b@.len() // checks same_bytes with check_bytes in checks::access::shares::audience_and_link_limits
        && forall |i: int| 0 <= i < a@.len() ==> a@[i] == b@[i]));
}

spec fn duplicate(ids: Seq<IdFacts>) -> bool {
    exists |i: int, j: int| 0 <= i < j < ids.len()
        && (#[trigger] ids[i]).bytes@ == (#[trigger] ids[j]).bytes@
}

pub fn check_distinct(ids: &[IdFacts]) {
    let unique = distinct(ids);
    assert(!unique == duplicate(ids@)); // checks distinct_ids with check_distinct in checks::access::shares::audience_and_link_limits
}

spec fn bad_name(id: IdFacts) -> bool {
    let name = id.bytes@;
    id.trimmed != name.len() || name.len() == 0 || name.len() > 128
        || exists |i: int| 0 <= i < name.len() && (#[trigger] name[i] < 32 || name[i] == 127)
}

pub fn check_names(kind: Audience, ids: &[IdFacts]) {
    let valid = audience(kind, ids);
    let ghost bad = exists |i: int| 0 <= i < ids@.len() && bad_name(#[trigger] ids@[i]);
    assert(valid == match kind { // checks audience_rule with check_names in checks::access::shares::audience_and_link_limits
        Audience::Public => true,
        Audience::Organization => ids@.len() == 1 && !bad,
        Audience::Users => ids@.len() > 0 && ids@.len() < 101 && !bad && !duplicate(ids@),
    });
}

spec fn hex(bytes: Seq<u8>) -> bool {
    bytes.len() == 64 && !(exists |i: int| 0 <= i < bytes.len() &&
        (#[trigger] bytes[i] < 48 || (bytes[i] > 57 && bytes[i] < 97) || bytes[i] > 102))
}

pub fn check_digest(bytes: &[u8]) {
    let valid = lower_hex64(bytes);
    assert(valid == hex(bytes@)); // checks digest_rule with check_digest in checks::access::shares::audience_and_link_limits
}

pub fn check_link(kind: Audience, names: &[IdFacts], digest: &[u8], accepted: &[IdFacts]) {
    let valid = link(kind, names, digest, accepted);
    let ghost allowed = forall |i: int| 0 <= i < accepted@.len() ==> {
        let value = (#[trigger] accepted@[i]).bytes@;
        1 <= value.len() <= 128 && (kind == Audience::Users ==>
            exists |j: int| 0 <= j < names@.len() && (#[trigger] names@[j]).bytes@ == value)
    };
    assert(valid == (audience_rule(kind, names@) && hex(digest@) && accepted@.len() < 1001 // checks link_rule with check_link in checks::access::shares::audience_and_link_limits
        && !duplicate(accepted@) && allowed));
}

pub fn check_incoming(linked: bool, accepted: bool, member: Option<bool>, legacy: bool) {
    let result = incoming(linked, accepted, member, legacy);
    assert(match member { None => member.is_none(), Some(v) => member == Some(v) });
    assert(result == if linked { accepted && member != Some(false) } else { legacy }); // checks incoming_rule with check_incoming in checks::access::shares::later_recipients_and_wrong_organizations
}

pub fn check_recipient_lists(share: &ResourceShare, who: &SubjectId, orgs: &[SubjectId]) {
    let present = share.incoming_for(who, orgs);
    let ghost member = |x: SubjectId| exists |i: int| 0 <= i < orgs@.len()
        && (#[trigger] orgs@[i]).0@ == x.0@;
    assert(present == match share.link { // checks incoming_recipient with check_recipient_lists in checks::access::shares::later_recipients_and_wrong_organizations
        None => member(share.target_org_id),
        Some(link) => {
            let names = link.accepted_subjects@;
            let accepted = exists |i: int| 0 <= i < names.len() && (#[trigger] names[i]).0@ == who.0@;
            accepted && match link.audience {
                AgentShareAudience::Organization { organization_id } => member(organization_id),
                _ => true,
            }
        },
    });
    let p = SubjectId("a".to_owned());
    let q = SubjectId("b".to_owned());
    let r = SubjectId("c".to_owned());
    let users = AgentShareAudience::Users { subjects: vec![p.clone(), q.clone(), r.clone()] };
    let last = users.allows_subject(&r);
    let absent = users.allows_subject(&SubjectId("d".to_owned()));
    let org = AgentShareAudience::Organization { organization_id: p.clone() };
    let any = org.allows_subject(&q);
    assert(match users { AgentShareAudience::Users { subjects } => subjects@[2].0@ == r.0@, _ => false });
    assert("d"@ != "a"@ && "d"@ != "b"@ && "d"@ != "c"@);
    assert(last && any && !absent);
}

pub proof fn recipient_boundaries() {
    assert(incoming_rule(false, false, Some(false), true));
    assert(!incoming_rule(false, true, Some(true), false));
    assert(incoming_rule(true, true, None, false));
    assert(incoming_rule(true, true, Some(true), false));
    assert(!incoming_rule(true, false, Some(true), true));
    assert(!incoming_rule(true, true, Some(false), true));
    let a = IdFacts { bytes: &[97u8], trimmed: 1 };
    let b = IdFacts { bytes: &[98u8], trimmed: 1 };
    let blank = IdFacts { bytes: &[32u8], trimmed: 0 };
    assert(same_bytes(&[], &[]));
    assert(!same_bytes(&[1u8,2], &[1u8,3]));
    assert(!same_bytes(a.bytes, b.bytes));
    assert(distinct_ids(seq![a,b]));
    assert(seq![a,b,a][0] == a && seq![a,b,a][2] == a);
    assert(!distinct_ids(seq![a,b,a]));
    assert(!audience_rule(Audience::Users, seq![]));
    assert(audience_rule(Audience::Users, seq![a]));
    assert(!audience_rule(Audience::Users, seq![a,blank]));
    assert(!audience_rule(Audience::Organization, seq![blank]));
    assert(accepted_id(Audience::Public, seq![], blank));
    assert(accepted_id(Audience::Organization, seq![a], blank));
    assert(seq![a,b][1] == b);
    assert(accepted_id(Audience::Users, seq![a,b], b));
    assert(!accepted_id(Audience::Users, seq![a], b));
    assert(!clean_id(IdFacts { bytes: &[31u8], trimmed: 1 }));
    assert(clean_id(IdFacts { bytes: &[126u8], trimmed: 1 }));
    assert(!clean_id(IdFacts { bytes: &[127u8], trimmed: 1 }));
    let full = IdFacts { bytes: &[97u8; 128usize], trimmed: 128 };
    let long = IdFacts { bytes: &[97u8; 129usize], trimmed: 129 };
    assert(clean_id(full) && !clean_id(long));
    assert(accepted_id(Audience::Public, seq![], full));
    assert(!accepted_id(Audience::Public, seq![], long));
    assert(!accepted_id(Audience::Public, seq![], IdFacts { bytes: &[], trimmed: 0 }));
}

pub proof fn digest_boundaries() {
    let good = Seq::new(64, |i: int| 48u8);
    assert(digest_rule(good));
    assert(!digest_rule(good.drop_last()));
    assert(!digest_rule(good.push(48)));
    assert(digest_rule(good.update(63, 57)));
    assert(digest_rule(good.update(63, 97)));
    assert(digest_rule(good.update(63, 102)));
    assert(good.update(63, 47)[63] == 47);
    assert(!digest_rule(good.update(63, 47)));
    assert(good.update(63, 58)[63] == 58);
    assert(!digest_rule(good.update(63, 58)));
    assert(good.update(63, 96)[63] == 96);
    assert(!digest_rule(good.update(63, 96)));
    assert(good.update(63, 103)[63] == 103);
    assert(!digest_rule(good.update(63, 103)));
}

// Distinct printable two-byte names give concrete witnesses for both maxima.
pub proof fn list_boundaries() {
    let digest = Seq::new(64, |i: int| 97u8);
    let ids = Seq::new(1000, |i: int| IdFacts {
        bytes: &[(33 + i / 64) as u8, (33 + i % 64) as u8], trimmed: 2,
    });
    assert forall |i: int| 0 <= i < 1000 implies clean_id(#[trigger] ids[i]) by {
        assert(ids[i].bytes@.len() == 2);
        assert(33 <= ids[i].bytes@[0] < 127 && 33 <= ids[i].bytes@[1] < 127);
    }
    assert forall |i: int, j: int| 0 <= i < j < 1000 implies
        !same_bytes((#[trigger] ids[i]).bytes, (#[trigger] ids[j]).bytes) by {
        assert(ids[i].bytes@[0] != ids[j].bytes@[0] || ids[i].bytes@[1] != ids[j].bytes@[1]);
    }
    assert(distinct_ids(ids));
    assert(audience_rule(Audience::Users, ids.take(100)));
    assert(!audience_rule(Audience::Users, ids.take(101)));
    assert(link_rule(Audience::Public, seq![], digest, seq![]));
    assert(link_rule(Audience::Public, seq![], digest, ids));
    let next = IdFacts { bytes: &[126u8], trimmed: 1 };
    assert(!link_rule(Audience::Public, seq![], digest, ids.push(next)));
}

pub fn check_actor_attribution_fields(actor: &ResourceActor) {
    let result = cma_types::resource_access::actor_attribution_inputs(actor);
    assert((result.0 is Api) == (actor is Api)); // checks actor_attribution_fields with check_actor_attribution_fields in checks::access::actor_and_owner_forms
    match actor {
        ResourceActor::Api { subject, .. }
        | ResourceActor::Human { subject }
        | ResourceActor::Trigger { subject, .. } => assert(result.1 == Some(subject)),
        ResourceActor::Channel { .. } => assert(result.1.is_none() && result.2.is_none()),
    }
}

pub fn check_digest_text_valid(digest: &str) {
    let accepted = cma_types::resource_access::digest_valid(digest);
    let ghost bytes = digest.spec_bytes();
    let ghost alphabet = forall|i: int| 0 <= i < bytes.len() ==> !(#[trigger] bytes[i] < 48 || bytes[i] > 102 || (57 < bytes[i] && bytes[i] < 97));
    assert(accepted == (bytes.len() == 64 && alphabet)); // checks digest_text_valid with check_digest_text_valid in checks::access::shares::audience_and_link_limits
}
}
