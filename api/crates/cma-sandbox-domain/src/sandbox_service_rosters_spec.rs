use cma_types::content_digest::order::{first_difference, lex_less, lex_order_excludes_reverse, symbol};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn service_order_prefix(services: &[ServiceId], end: int) -> bool {
    forall |i: int| 1 <= i < end ==> lex_less(
        encode_utf8(services@[i - 1].0@), encode_utf8((#[trigger] services@[i]).0@),
    )
}

pub open spec fn service_roster_order_result(services: &[ServiceId], valid: bool) -> bool {
    &&& (valid <==> service_order_prefix(services, services@.len() as int))
    &&& (valid ==> service_roster_distinct(services))
}

pub open spec fn service_member(services: &[ServiceId], service: Seq<char>) -> bool {
    exists |i: int| 0 <= i < services@.len() && (#[trigger] services@[i]).0@ == service
}

pub open spec fn service_roster_distinct(services: &[ServiceId]) -> bool {
    forall |i: int, j: int| 0 <= i < j < services@.len()
        ==> (#[trigger] services@[i]).0@ != (#[trigger] services@[j]).0@
}

proof fn service_lex_transitive(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
    requires lex_less(a,b), lex_less(b,c),
    ensures lex_less(a,c),
{
    let i = choose |i: int| first_difference(a,b,i);
    let j = choose |j: int| first_difference(b,c,j);
    let k = if i <= j { i } else { j };
    if i < j {
        assert(symbol(b,k) == symbol(c,k));
    } else if j < i {
        assert(symbol(a,k) == symbol(b,k));
    }
    assert forall |m: int| 0 <= m < k implies #[trigger] symbol(a,m) == #[trigger] symbol(c,m) by {
        assert(symbol(a,m) == symbol(b,m));
        assert(symbol(b,m) == symbol(c,m));
    }
    assert(first_difference(a,c,k));
}

proof fn service_order_pair(services: &[ServiceId], left: int, right: int)
    requires service_order_prefix(services, services@.len() as int), 0 <= left < right < services@.len(),
    ensures lex_less(encode_utf8(services@[left].0@), encode_utf8(services@[right].0@)),
    decreases right - left,
{
    assert(lex_less(encode_utf8(services@[right - 1].0@), encode_utf8(services@[right].0@)));
    if left + 1 < right {
        service_order_pair(services, left, right - 1);
        service_lex_transitive(encode_utf8(services@[left].0@),
            encode_utf8(services@[right - 1].0@), encode_utf8(services@[right].0@));
    }
}

pub proof fn service_order_no_repeats(services: &[ServiceId])
    requires service_order_prefix(services, services@.len() as int),
    ensures service_roster_distinct(services),
{
    assert forall |i: int, j: int| 0 <= i < j < services@.len()
        implies (#[trigger] services@[i]).0@ != (#[trigger] services@[j]).0@ by {
        service_order_pair(services, i, j);
        lex_order_excludes_reverse(encode_utf8(services@[i].0@), encode_utf8(services@[j].0@));
    }
}

pub open spec fn service_roster_membership_result(services: &[ServiceId], service: &str, found: bool) -> bool {
    found <==> service_member(services, service@)
}

}
