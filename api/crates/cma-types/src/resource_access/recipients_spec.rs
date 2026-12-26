verus! {
pub open spec fn same_bytes(a: &[u8], b: &[u8]) -> bool { a@ =~= b@ }

pub open spec fn unique_prefix(ids: Seq<IdFacts>, n: int) -> bool {
    forall |i: int, j: int| 0 <= i < j < n ==>
        !same_bytes((#[trigger] ids[i]).bytes, (#[trigger] ids[j]).bytes)
}

pub open spec fn distinct_ids(ids: Seq<IdFacts>) -> bool {
    unique_prefix(ids, ids.len() as int)
}

pub open spec fn clean_id(id: IdFacts) -> bool {
    &&& 1 <= id.bytes@.len() <= 128
    &&& id.trimmed == id.bytes@.len()
    &&& forall |i: int| 0 <= i < id.bytes@.len() ==>
        (#[trigger] id.bytes@[i]) >= 32 && id.bytes@[i] != 127
}

// Public has no name constraint. Organization has one clean identifier.
// Users has 1 to 100 clean identifiers and no two may have the same bytes.
pub open spec fn audience_rule(kind: Audience, ids: Seq<IdFacts>) -> bool {
    match kind {
        Audience::Public => true,
        Audience::Organization => ids.len() == 1 && clean_id(ids[0]),
        Audience::Users => 1 <= ids.len() <= 100 && distinct_ids(ids)
            && forall |i: int| 0 <= i < ids.len() ==> clean_id(#[trigger] ids[i]),
    }
}

pub open spec fn digest_rule(bytes: Seq<u8>) -> bool {
    bytes.len() == 64 && forall |i: int| 0 <= i < 64 ==>
        48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102
}

// Only Users requires presence in the named list. Whitespace and controls
// in an accepted ID are not grounds for rejection on the other two links.
pub open spec fn accepted_id(kind: Audience, ids: Seq<IdFacts>, who: IdFacts) -> bool {
    1 <= who.bytes@.len() <= 128 && (kind != Audience::Users ||
        exists |i: int| 0 <= i < ids.len() && same_bytes((#[trigger] ids[i]).bytes, who.bytes))
}

pub open spec fn link_rule(kind: Audience, ids: Seq<IdFacts>, digest: Seq<u8>,
                           accepted: Seq<IdFacts>) -> bool {
    &&& audience_rule(kind, ids)
    &&& digest_rule(digest)
    &&& accepted.len() <= 1000
    &&& distinct_ids(accepted)
    &&& forall |i: int| 0 <= i < accepted.len() ==> accepted_id(kind, ids, #[trigger] accepted[i])
}

// Link acceptance and current organization membership are independent.
// The legacy target is relevant only without a link.
pub open spec fn incoming_rule(link: bool, accepted: bool, org: Option<bool>, legacy: bool) -> bool {
    (!link && legacy) || (link && accepted && (org.is_none() || org == Some(true)))
}
}
