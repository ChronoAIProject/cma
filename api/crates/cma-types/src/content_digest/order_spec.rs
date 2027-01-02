use vstd::std_specs::slice::{cmp_fn_total_on, compare_le};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn symbol(bytes: Seq<u8>, i: int) -> int {
    if 0 <= i < bytes.len() { bytes[i] as int } else { -1 }
}
pub open spec fn first_difference(a: Seq<u8>, b: Seq<u8>, i: int) -> bool {
    &&& 0 <= i
    &&& symbol(a, i) < symbol(b, i)
    &&& forall |j: int| 0 <= j < i ==> #[trigger] symbol(a,j) == #[trigger] symbol(b,j)
}
pub open spec fn lex_less(a: Seq<u8>, b: Seq<u8>) -> bool {
    exists |i: int| #[trigger] first_difference(a,b,i)
}
pub proof fn lex_order_excludes_reverse(a: Seq<u8>, b: Seq<u8>)
    ensures lex_less(a,b) ==> a != b && !lex_less(b,a),
{
    if lex_less(a,b) {
        let i = choose |i:int| first_difference(a,b,i);
        if lex_less(b,a) {
            let j = choose |j:int| first_difference(b,a,j);
            if i < j {
                assert(symbol(a,i) == symbol(b,i));
            } else if j < i {
                assert(symbol(a,j) == symbol(b,j));
            }
        }
    }
}

pub open spec fn cmp_total(a: Seq<u8>, b: Seq<u8>) -> bool {
    a == b || lex_less(a, b) || lex_less(b, a)
}

pub open spec fn cmp_rule(a: Seq<u8>, b: Seq<u8>, result: Ordering) -> bool {
    match result {
        Ordering::Less => lex_less(a,b),
        Ordering::Equal => a == b,
        Ordering::Greater => lex_less(b,a),
    }
}

pub open spec fn key_order<T>(a: (&str, T), b: (&str, T)) -> bool {
    a.0.spec_bytes() == b.0.spec_bytes() || lex_less(a.0.spec_bytes(), b.0.spec_bytes())
}

pub open spec fn ordered_entries<T>(entries: Seq<(&str, T)>) -> bool {
    forall |i: int, j: int| 0 <= i < j < entries.len()
        ==> #[trigger] key_order(entries[i], entries[j])
}

pub open spec fn ordered_permutation<T>(input: Seq<(&str, T)>, output: Seq<(&str, T)>) -> bool {
    &&& ordered_entries(output)
    &&& output.len() == input.len()
    &&& output.to_multiset() == input.to_multiset()
}
}
