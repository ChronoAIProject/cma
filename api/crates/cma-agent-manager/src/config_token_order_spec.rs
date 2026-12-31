verus! {

use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn config_token_precedes_at(left: Seq<u8>, right: Seq<u8>, cut: int) -> bool {
    &&& 0 <= cut <= left.len()
    &&& cut < right.len()
    &&& forall|i: int| 0 <= i < cut ==> #[trigger] left[i] == right[i]
    &&& (cut == left.len() || left[cut] < right[cut])
}

pub open spec fn config_token_less(left: Seq<u8>, right: Seq<u8>) -> bool {
    exists|cut: int| #[trigger] config_token_precedes_at(left, right, cut)
}

pub open spec fn config_token_order_rule(left: Seq<u8>, right: Seq<u8>, order: Ordering) -> bool {
    match order {
        Ordering::Less => config_token_less(left, right),
        Ordering::Equal => left == right,
        Ordering::Greater => config_token_less(right, left),
    }
}

pub open spec fn token_values(tokens: Seq<&str>) -> Set<Seq<u8>> {
    tokens.map_values(|value: &str| value.spec_bytes()).to_set()
}

pub open spec fn tokens_strictly_ascending(tokens: Seq<&str>) -> bool {
    forall|i: int, j: int| #![trigger tokens[i], tokens[j]] 0 <= i < j < tokens.len()
        ==> config_token_less(tokens[i].spec_bytes(), tokens[j].spec_bytes())
}

pub open spec fn sorted_unique_config_tokens_rule(input: Seq<&str>, output: Seq<&str>) -> bool {
    tokens_strictly_ascending(output) && token_values(output) == token_values(input)
}

}
