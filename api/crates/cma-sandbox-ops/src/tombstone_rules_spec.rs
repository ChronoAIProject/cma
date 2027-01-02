use vstd::std_specs::slice::{cmp_fn_total_on, compare_le};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn directory_symbol(bytes: Seq<u8>, position: int) -> int {
    if 0 <= position < bytes.len() { bytes[position] as int } else { -1 }
}

pub open spec fn directory_difference(left: Seq<u8>, right: Seq<u8>, position: int) -> bool {
    &&& 0 <= position
    &&& directory_symbol(left, position) < directory_symbol(right, position)
    &&& forall |i: int| 0 <= i < position ==>
        #[trigger] directory_symbol(left, i) == #[trigger] directory_symbol(right, i)
}

pub open spec fn directory_less(left: Seq<u8>, right: Seq<u8>) -> bool {
    exists |i: int| #[trigger] directory_difference(left, right, i)
}

pub open spec fn directory_byte_order_rule(left: Seq<u8>, right: Seq<u8>, result: Ordering) -> bool {
    match result {
        Ordering::Less => directory_less(left, right),
        Ordering::Equal => left == right,
        Ordering::Greater => directory_less(right, left),
    }
}

pub open spec fn tombstone_before(left: Tombstone, right: Tombstone) -> bool {
    directory_less(left.1.spec_bytes(), right.1.spec_bytes())
        || (left.1.spec_bytes() == right.1.spec_bytes()
            && directory_less(left.2.spec_bytes(), right.2.spec_bytes()))
}

pub open spec fn same_directory(left: Tombstone, right: Tombstone) -> bool {
    &&& left.0@ == right.0@
    &&& left.1.spec_bytes() == right.1.spec_bytes()
    &&& left.2.spec_bytes() == right.2.spec_bytes()
}

pub open spec fn admitted_tombstone(home: &str, row: Tombstone) -> bool {
    &&& row.0@ == home@
    &&& row.2@.len() > 0
    &&& row.1.spec_bytes().len() > 0
    &&& row.1.spec_bytes()[0] == b'/'
}

pub open spec fn preserves_directory(output: Seq<Tombstone>, row: Tombstone) -> bool {
    exists |j: int| 0 <= j < output.len() && #[trigger] same_directory(row, output[j])
}

pub open spec fn normalized_tombstones(input: Seq<Tombstone>, output: Seq<Tombstone>) -> bool {
    &&& forall |i: int, j: int| 0 <= i < j < output.len() ==>
        #[trigger] tombstone_before(output[i], output[j])
    &&& forall |i: int| 0 <= i < output.len() ==> input.contains(#[trigger] output[i])
    &&& forall |i: int| 0 <= i < input.len() ==> #[trigger] preserves_directory(output, input[i])
}

pub open spec fn normalize_tombstones_rule(
    home: &str, input: Seq<Tombstone>, result: Option<Vec<Tombstone>>,
) -> bool {
    &&& (result is Some <==> forall |i: int| 0 <= i < input.len() ==>
        admitted_tombstone(home, #[trigger] input[i]))
    &&& (result matches Some(rows) ==> normalized_tombstones(input, rows@))
}

pub open spec fn directory_order(left: Tombstone, right: Tombstone, order: Ordering) -> bool {
    match order {
        Ordering::Less => tombstone_before(left, right),
        Ordering::Equal => left.1.spec_bytes() == right.1.spec_bytes()
            && left.2.spec_bytes() == right.2.spec_bytes(),
        Ordering::Greater => tombstone_before(right, left),
    }
}

pub open spec fn directory_nondecreasing(left: Tombstone, right: Tombstone) -> bool {
    tombstone_before(left, right) || same_directory(left, right)
}

proof fn exclusive(left: Seq<u8>, right: Seq<u8>)
    requires directory_less(left, right)
    ensures left != right, !directory_less(right, left)
{
    let i = choose |i: int| directory_difference(left, right, i);
    if directory_less(right, left) {
        let j = choose |j: int| directory_difference(right, left, j);
        if i < j {
            assert(directory_symbol(left, i) == directory_symbol(right, i));
        } else if j < i {
            assert(directory_symbol(left, j) == directory_symbol(right, j));
        }
    }
}

proof fn transitive(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
    requires directory_less(a, b), directory_less(b, c)
    ensures directory_less(a, c)
{
    let i = choose |i: int| directory_difference(a, b, i);
    let j = choose |j: int| directory_difference(b, c, j);
    let first = if i < j { i } else { j };
    if i < j {
        assert(directory_symbol(b, first) == directory_symbol(c, first));
    } else if j < i {
        assert(directory_symbol(a, first) == directory_symbol(b, first));
    }
    assert forall |k: int| 0 <= k < first implies
        #[trigger] directory_symbol(a, k) == #[trigger] directory_symbol(c, k) by {
        assert(directory_symbol(a, k) == directory_symbol(b, k));
        assert(directory_symbol(b, k) == directory_symbol(c, k));
    }
    assert(directory_difference(a, c, first));
}

proof fn first_difference(left: Seq<u8>, right: Seq<u8>, index: int)
    requires 0 <= index, directory_symbol(left, index) != directory_symbol(right, index)
    ensures directory_less(left, right) || directory_less(right, left)
    decreases index
{
    if exists |i: int| 0 <= i < index && directory_symbol(left, i) != directory_symbol(right, i) {
        let i = choose |i: int| 0 <= i < index && directory_symbol(left, i) != directory_symbol(right, i);
        first_difference(left, right, i);
    } else if directory_symbol(left, index) < directory_symbol(right, index) {
        assert(directory_difference(left, right, index));
    } else {
        assert(directory_difference(right, left, index));
    }
}

proof fn total(left: Seq<u8>, right: Seq<u8>)
    ensures left == right || directory_less(left, right) || directory_less(right, left)
{
    if left.len() != right.len() {
        let index = if left.len() < right.len() { left.len() } else { right.len() };
        first_difference(left, right, index as int);
    } else if left != right {
        assert(exists |i: int| 0 <= i < left.len() && left[i] != right[i]) by {
            if !(exists |i: int| 0 <= i < left.len() && left[i] != right[i]) {
                assert(left =~= right);
            }
        }
        let i = choose |i: int| 0 <= i < left.len() && left[i] != right[i];
        first_difference(left, right, i);
    }
}

proof fn strict_pair(left: Tombstone, right: Tombstone)
    requires tombstone_before(left, right)
    ensures !tombstone_before(right, left), !same_directory(left, right),
        left.1.spec_bytes() != right.1.spec_bytes() || left.2.spec_bytes() != right.2.spec_bytes()
{
    if directory_less(left.1.spec_bytes(), right.1.spec_bytes()) {
        exclusive(left.1.spec_bytes(), right.1.spec_bytes());
    } else {
        exclusive(left.2.spec_bytes(), right.2.spec_bytes());
    }
}

proof fn ordered_pair(a: Tombstone, b: Tombstone, c: Tombstone)
    requires tombstone_before(a, b), tombstone_before(b, c)
    ensures tombstone_before(a, c)
{
    if directory_less(a.1.spec_bytes(), b.1.spec_bytes()) {
        if directory_less(b.1.spec_bytes(), c.1.spec_bytes()) {
            transitive(a.1.spec_bytes(), b.1.spec_bytes(), c.1.spec_bytes());
        }
    } else if !directory_less(b.1.spec_bytes(), c.1.spec_bytes()) {
        transitive(a.2.spec_bytes(), b.2.spec_bytes(), c.2.spec_bytes());
    }
}

proof fn prove_total_order<'a, F: FnMut(&Tombstone<'a>, &Tombstone<'a>) -> Ordering>(
    compare: F, rows: Seq<Tombstone<'a>>,
)
    requires forall |a: Tombstone, b: Tombstone, order: Ordering|
        #[trigger] call_ensures(compare, (&a, &b), order) ==> directory_order(a, b, order)
    ensures cmp_fn_total_on(compare, rows)
{
    assert forall |i: int, j: int, first: Ordering, second: Ordering|
        0 <= i < rows.len() && 0 <= j < rows.len()
        && #[trigger] call_ensures(compare, (&rows[i], &rows[j]), first)
        && #[trigger] call_ensures(compare, (&rows[j], &rows[i]), second)
        implies second == match first {
            Ordering::Less => Ordering::Greater,
            Ordering::Equal => Ordering::Equal,
            Ordering::Greater => Ordering::Less,
        } by {
        if tombstone_before(rows[i], rows[j]) {
            strict_pair(rows[i], rows[j]);
        }
        if tombstone_before(rows[j], rows[i]) {
            strict_pair(rows[j], rows[i]);
        }
    }
    assert forall |i: int, j: int, first: Ordering, second: Ordering|
        0 <= i < rows.len() && 0 <= j < rows.len()
        && #[trigger] call_ensures(compare, (&rows[i], &rows[j]), first)
        && #[trigger] call_ensures(compare, (&rows[i], &rows[j]), second)
        implies first == second by {
        if tombstone_before(rows[i], rows[j]) {
            strict_pair(rows[i], rows[j]);
        }
        if tombstone_before(rows[j], rows[i]) {
            strict_pair(rows[j], rows[i]);
        }
    }
    assert forall |i: int, j: int, k: int, first: Ordering, second: Ordering, third: Ordering|
        0 <= i < rows.len() && 0 <= j < rows.len() && 0 <= k < rows.len()
        && #[trigger] call_ensures(compare, (&rows[i], &rows[j]), first)
        && #[trigger] call_ensures(compare, (&rows[j], &rows[k]), second)
        && #[trigger] call_ensures(compare, (&rows[i], &rows[k]), third)
        && first != Ordering::Greater && second != Ordering::Greater
        implies third != Ordering::Greater &&
            (first == Ordering::Less || second == Ordering::Less ==> third == Ordering::Less) by {
        if first == Ordering::Less && second == Ordering::Less {
            ordered_pair(rows[i], rows[j], rows[k]);
        }
        if tombstone_before(rows[i], rows[k]) {
            strict_pair(rows[i], rows[k]);
        }
    }
}

proof fn prove_sorted<'a, F: FnMut(&Tombstone<'a>, &Tombstone<'a>) -> Ordering>(
    compare: F, input: Seq<Tombstone<'a>>, sorted: Seq<Tombstone<'a>>, home: &str,
)
    requires
        sorted.to_multiset() == input.to_multiset(),
        forall |i: int| 0 <= i < input.len() ==> admitted_tombstone(home, #[trigger] input[i]),
        forall |i: int, j: int| 0 <= i < j < sorted.len() ==>
            #[trigger] compare_le(compare, sorted[i], sorted[j]),
        forall |a: Tombstone, b: Tombstone| #[trigger] call_ensures(compare, (&a, &b), Ordering::Greater)
            <==> tombstone_before(b, a),
    ensures
        forall |i: int| 0 <= i < sorted.len() ==> admitted_tombstone(home, #[trigger] sorted[i]),
        forall |i: int, j: int| 0 <= i < j < sorted.len() ==>
            #[trigger] directory_nondecreasing(sorted[i], sorted[j]),
{
    assert forall |i: int| 0 <= i < sorted.len() implies admitted_tombstone(home, #[trigger] sorted[i]) by {
        vstd::seq_lib::to_multiset_contains(input, sorted[i]);
        vstd::seq_lib::to_multiset_contains(sorted, sorted[i]);
        let j = choose |j: int| 0 <= j < input.len() && input[j] == sorted[i];
    }
    assert forall |i: int, j: int| 0 <= i < j < sorted.len() implies
        #[trigger] directory_nondecreasing(sorted[i], sorted[j]) by {
        let a = sorted[i];
        let b = sorted[j];
        total(a.1.spec_bytes(), b.1.spec_bytes());
        total(a.2.spec_bytes(), b.2.spec_bytes());
        assert(compare_le(compare, a, b));
        if tombstone_before(b, a) {
            assert(call_ensures(compare, (&a, &b), Ordering::Greater));
        }
    }
}

proof fn prove_next(input: Seq<Tombstone>, rows: Seq<Tombstone>, unique: Seq<Tombstone>, index: int, home: &str)
    requires
        0 <= index < rows.len(),
        rows.to_multiset() == input.to_multiset(),
        forall |i: int| 0 <= i < rows.len() ==> admitted_tombstone(home, #[trigger] rows[i]),
        forall |i: int, j: int| 0 <= i < j < rows.len() ==>
            #[trigger] directory_nondecreasing(rows[i], rows[j]),
        forall |i: int| 0 <= i < unique.len() ==> rows.subrange(0, index).contains(#[trigger] unique[i]),
        index > 0 ==> !same_directory(rows[index - 1], rows[index]),
    ensures
        input.contains(rows[index]),
        forall |i: int| 0 <= i < unique.len() ==> #[trigger] tombstone_before(unique[i], rows[index]),
{
    vstd::seq_lib::to_multiset_contains(input, rows[index]);
    vstd::seq_lib::to_multiset_contains(rows, rows[index]);
    assert forall |i: int| 0 <= i < unique.len() implies #[trigger] tombstone_before(unique[i], rows[index]) by {
        let j = choose |j: int| 0 <= j < index && rows[j] == unique[i];
        assert(directory_nondecreasing(rows[j], rows[index]));
        if same_directory(rows[j], rows[index]) && j < index - 1 {
            assert(directory_nondecreasing(rows[j], rows[index - 1]));
            assert(directory_nondecreasing(rows[index - 1], rows[index]));
            if tombstone_before(rows[j], rows[index - 1]) {
                strict_pair(rows[j], rows[index - 1]);
            }
        }
    }
}

proof fn prove_presence(
    rows: Seq<Tombstone>, prior: Seq<Tombstone>, next: Seq<Tombstone>,
    index: int, distinct: bool, home: &str,
)
    requires
        0 <= index < rows.len(),
        forall |i: int| 0 <= i < rows.len() ==> admitted_tombstone(home, #[trigger] rows[i]),
        forall |i: int| 0 <= i < prior.len() ==> rows.subrange(0, index).contains(#[trigger] prior[i]),
        forall |i: int| 0 <= i < index ==> #[trigger] preserves_directory(prior, rows[i]),
        index > 0 ==> prior.len() > 0 && same_directory(rows[index - 1], prior.last()),
        distinct ==> next == prior.push(rows[index]),
        !distinct ==> index > 0 && next == prior
            && rows[index].1.spec_bytes() == rows[index - 1].1.spec_bytes()
            && rows[index].2.spec_bytes() == rows[index - 1].2.spec_bytes(),
    ensures
        forall |i: int| 0 <= i < next.len() ==> rows.subrange(0, index + 1).contains(#[trigger] next[i]),
        forall |i: int| 0 <= i <= index ==> #[trigger] preserves_directory(next, rows[i]),
        next.len() > 0 && same_directory(rows[index], next.last()),
{
    assert forall |i: int| 0 <= i < next.len() implies rows.subrange(0, index + 1).contains(#[trigger] next[i]) by {
        if i < prior.len() {
            let j = choose |j: int| 0 <= j < index && rows.subrange(0, index)[j] == prior[i];
            assert(rows.subrange(0, index + 1)[j] == next[i]);
        } else {
            assert(rows.subrange(0, index + 1)[index] == next[i]);
        }
    }
    assert forall |i: int| 0 <= i <= index implies #[trigger] preserves_directory(next, rows[i]) by {
        if i < index {
            assert(preserves_directory(prior, rows[i]));
            let j = choose |j: int| 0 <= j < prior.len() && same_directory(rows[i], prior[j]);
            assert(same_directory(rows[i], next[j]));
        } else {
            assert(next.last() == next[next.len() - 1]);
            assert(same_directory(rows[index], next[next.len() - 1]));
        }
    }
}
}
