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

proof fn lemma_token_order_transitive(first: Seq<u8>, middle: Seq<u8>, last: Seq<u8>)
    requires config_token_less(first, middle), config_token_less(middle, last),
    ensures config_token_less(first, last),
{
    let left = choose|cut: int| #[trigger] config_token_precedes_at(first, middle, cut);
    let right = choose|cut: int| #[trigger] config_token_precedes_at(middle, last, cut);
    let cut = if left < right { left } else { right };
    assert forall|i: int| 0 <= i < cut implies #[trigger] first[i] == last[i] by {
        assert(first[i] == middle[i] && middle[i] == last[i]);
    };
    if left < right {
        assert(middle[cut] == last[cut]);
    } else if right < left {
        assert(first[cut] == middle[cut]);
    }
    assert(config_token_precedes_at(first, last, cut));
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

pub proof fn lemma_strict_token_count(tokens: Seq<&str>)
    requires tokens_strictly_ascending(tokens),
    ensures token_values(tokens).len() == tokens.len(),
{
    let values = tokens.map_values(|value: &str| value.spec_bytes());
    assert forall|i: int, j: int| #![trigger values[i], values[j]]
        0 <= i < values.len() && 0 <= j < values.len() && i != j
        implies values[i] != values[j] by {
        assert(values[i] == tokens[i].spec_bytes());
        assert(values[j] == tokens[j].spec_bytes());
        let (lo, hi) = if i < j { (i, j) } else { (j, i) };
        assert(config_token_less(tokens[lo].spec_bytes(), tokens[hi].spec_bytes()));
        let cut = choose|cut: int| #[trigger] config_token_precedes_at(values[lo], values[hi], cut);
        assert(values[lo] != values[hi]);
    };
    values.unique_seq_to_set();
}

proof fn lemma_token_in_set(tokens: Seq<&str>, pos: int, token: &str)
    requires 0 <= pos < tokens.len(), token.spec_bytes() == tokens[pos].spec_bytes(),
    ensures token_values(tokens).contains(token.spec_bytes()),
{
    let bytes = tokens.map_values(|text: &str| text.spec_bytes());
    assert(bytes[pos] == token.spec_bytes());
    bytes.to_set_ensures();
}

proof fn lemma_token_push(tokens: Seq<&str>, token: &str)
    ensures token_values(tokens.push(token)) == token_values(tokens).insert(token.spec_bytes()),
{
    tokens.lemma_push_map_commute(|value: &str| value.spec_bytes(), token);
    tokens.map_values(|value: &str| value.spec_bytes()).lemma_push_to_set_commute(token.spec_bytes());
}

proof fn lemma_token_insertion(before: Seq<&str>, pos: int, token: &str, after: Seq<&str>)
    requires
        0 <= pos <= before.len(), tokens_strictly_ascending(before),
        after == before.insert(pos, token),
        forall|i: int| 0 <= i < pos ==>
            config_token_less((#[trigger] before[i]).spec_bytes(), token.spec_bytes()),
        forall|i: int| pos <= i < before.len() ==>
            config_token_less(token.spec_bytes(), (#[trigger] before[i]).spec_bytes()),
    ensures
        tokens_strictly_ascending(after),
        token_values(after) == token_values(before).insert(token.spec_bytes()),
{
    before.insert_ensures(pos, token);
    assert forall|i: int, j: int| #![trigger after[i], after[j]]
        0 <= i < j < after.len() implies
        config_token_less(after[i].spec_bytes(), after[j].spec_bytes()) by {
        let old_i = if i < pos { i } else { i - 1 };
        let old_j = if j < pos { j } else { j - 1 };
        if i == pos {
            assert(after[j] == before[old_j]);
        } else if j == pos {
            assert(after[i] == before[old_i]);
        } else {
            assert(after[i] == before[old_i] && after[j] == before[old_j]);
        }
    };
    let source = before.map_values(|text: &str| text.spec_bytes());
    let result = after.map_values(|text: &str| text.spec_bytes());
    assert(result =~= source.insert(pos, token.spec_bytes())) by {
        source.insert_ensures(pos, token.spec_bytes());
        assert forall|i: int| 0 <= i < result.len()
            implies result[i] == source.insert(pos, token.spec_bytes())[i] by {
            if i < pos {
                assert(after[i] == before[i]);
            } else if i > pos {
                assert(after[i] == before[i - 1]);
            }
        };
    };
    vstd::seq_lib::to_multiset_insert(source, pos, token.spec_bytes());
    result.to_set_ensures();
    source.to_set_ensures();
    assert(result.to_set() =~= source.to_set().insert(token.spec_bytes())) by {
        assert forall|key: Seq<u8>| #[trigger] result.to_set().contains(key) <==>
            source.to_set().insert(token.spec_bytes()).contains(key) by {
            vstd::seq_lib::to_multiset_contains(result, key);
            vstd::seq_lib::to_multiset_contains(source, key);
            broadcast use vstd::multiset::group_multiset_axioms;
        };
    };
}
}
