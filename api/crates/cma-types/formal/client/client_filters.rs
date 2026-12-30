use cma_types::activity::checked as filters;
use filters::{Bound, QueryError, Text, TimeError};

verus! {
pub fn check_ceil_ms(n: i128) {
    let m = filters::ceil_ms(n);
    assert(m == (n + 999999) / 1000000); // checks ceiling as core_ceil_ms with check_ceil_ms in checks::activity::fractional_bounds
}

pub fn check_bound(n: i128) {
    let stamp = [46u8,48,48,48,48,48,48,48,48,48,48,49,48,90];
    let b = filters::bound(Some(n),&stamp);
    assert(filters::first_dot(stamp@,0));
    assert(filters::first_zone(stamp@,0,13)) by {
        assert forall|i:int| 0 < i < 13 implies !filters::marker(#[trigger] stamp@[i]) by {}
    }
    assert(filters::significant(stamp@,10,13,12));
    match b {
        Bound::Parsed(m, tail) => {
            assert(m == n && tail.len() == 2); // checks parsed_bound as core_bound with check_bound in checks::activity::fractional_bounds
            assert(tail@[0] == 48 && tail@[1] == 49);
        },
        _ => assert(false),
    }
    let failure = filters::bound(None, &stamp);
    assert(failure is Invalid);
}

pub fn check_tail_lt() {
    let earlier = filters::tail_lt(&[49,50], &[49,50,49]);
    let later = filters::tail_lt(&[50], &[49,57]);
    let same = filters::tail_lt(&[49,50], &[49,50]);
    assert(earlier && !later && !same); // checks earlier_tail as core_tail_lt with check_tail_lt in checks::activity::fractional_bounds
}

pub fn check_to_millis(n: i128, tail: &[u8]) {
    let r = filters::to_millis(Bound::Parsed(n, tail));
    let ghost instant = n + (if tail.len() == 0 { 0int } else { 1int });
    assert(r.is_ok() == ((i64::MIN - 1) * 1000000 < instant <= i64::MAX * 1000000)); // checks milliseconds as core_to_millis with check_to_millis in checks::activity::fractional_bounds
    if let Ok(Some(m)) = r {
        assert((m-1) * 1000000 < instant <= m * 1000000);
    }
}

pub fn check_bounds() {
    let a = Bound::Parsed(0, &[49]);
    let b = Bound::Parsed(0, &[50]);
    assert((seq![49u8])[0] == 49);
    let good = filters::bounds(a,b);
    let reverse = filters::bounds(b,a);
    let invalid = filters::bounds(a,Bound::Invalid);
    if let Bound::Parsed(_,x) = a {
        if let Bound::Parsed(_,y) = b {
            assert(x@[0] < y@[0]);
            assert(exists|i: int| 0 <= i < x.len() && i < y.len() && x@[i] < y@[i]
                && (forall|j:int| 0 <= j < i ==> x@[j] == y@[j]));
        }
    }
    assert(good == Ok::<_,TimeError>((Some(1i64),Some(1i64)))); // checks ordered_bounds as core_bounds with check_bounds in checks::activity::fractional_bounds
    assert(reverse.is_err() && reverse->Err_0 is Order);
    assert(invalid.is_err() && invalid->Err_0 is Format);
}

pub fn check_days_policy(sec: u64, sub: u32) {
    let d = filters::days_policy(sec,sub);
    assert(d.is_some() == (sub == 0 && 86400 <= sec <= 371085174288000 && sec % 86400 == 0)); // checks whole_days as core_days_policy with check_days_policy in checks::activity::retention_uses_time_bounds_and_mapping_preserves_order
    assert(d.is_some() ==> d->Some_0 * 86400 == sec);
}

pub fn check_history(day: u32) {
    let start = filters::retention(Some(day),Some(1),Ok((Some(1),None)));
    let end = filters::retention(Some(day),Some(1),Ok((None,Some(1))));
    let absent = filters::retention(Some(day),None,Ok((None,None)));
    assert(start == Some((day,false)) && end == Some((day,true))); // checks retained as core_retention with check_history in checks::activity::retention_uses_time_bounds_and_mapping_preserves_order
    assert(absent.is_none());
}

pub fn check_cursor_ok() {
    let positive = filters::cursor_ok(&[43,48,49,58,32]);
    let negative = filters::cursor_ok(&[45,49,58,58]);
    let empty = filters::cursor_ok(&[45,49,58]);
    let space = filters::cursor_ok(&[32,49,58,50]);
    proof {
        let plus = seq![43u8, 48, 49, 58, 32];
        let minus = seq![45u8, 49, 58, 58];
        assert(filters::first_colon(plus, 3));
        assert(filters::first_colon(minus, 2));
        assert(filters::all_digits(plus, 1, 3));
        assert(filters::all_digits(minus, 1, 2));
        assert(filters::decimal_value(plus, 1, 3) == 1) by(compute);
        assert(filters::decimal_value(minus, 1, 2) == 1) by(compute);
    }
    assert(positive && negative && !empty && !space); // checks valid_cursor as core_cursor_ok with check_cursor_ok in checks::activity::actor_limit_cursor_time_precedence
}

pub fn check_query(requests: bool, limit: u32) {
    let r = filters::query(requests,None,limit,None,Ok(()));
    assert(r.is_ok() == (!requests && 1 <= limit <= 200)); // checks query_result as core_query with check_query in checks::activity::actor_limit_cursor_time_precedence
    assert(requests ==> r.is_err() && r->Err_0 is Actor);
    let bad_time = Err(TimeError::Format);
    let broken = filters::query(false,None,limit,Some(&[]),bad_time);
    assert(broken.is_err());
    assert((broken->Err_0 is Limit) == (limit == 0 || limit > 200));
    assert(1 <= limit <= 200 ==> broken->Err_0 is Cursor);
}

pub fn bounds_limits() {
    assert(filters::ceiling((-1000001) as i128,(-1) as i128));
    assert(filters::ceiling((-1000000) as i128,(-1) as i128));
    assert(filters::ceiling((-999999) as i128,0));
    assert(filters::ceiling(0,0) && filters::ceiling(1,1));
    assert(filters::ceiling(1000000,1) && filters::ceiling(1000001,2));
    assert(filters::ceiling(i128::MIN, (-170141183460469231731687303715884) as i128));
    assert(filters::ceiling(i128::MAX, 170141183460469231731687303715885));
    assert(filters::earlier_tail(seq![],seq![49u8],true));
    assert(filters::earlier_tail(seq![49u8],seq![49u8],false));
    assert(filters::parsed_bound(None,seq![],Bound::Invalid));
    assert(!filters::parsed_bound(Some(0),seq![],Bound::Invalid));
    let empty: &[u8] = &[];
    let digit: &[u8] = &[49];
    assert(filters::parsed_bound(Some(0),seq![46u8,48,48,48,48,48,48,48,48,48],Bound::Parsed(0,empty)));
    let ghost ten = seq![46u8,48,48,48,48,48,48,48,48,48,49];
    assert(ten.subrange(10,11) =~= digit@);
    assert forall|i:int| 0 < i < 11 implies !filters::marker(#[trigger] ten[i]) by {}
    assert(ten[0] == 46 && ten[10] == 49);
    assert(filters::parsed_bound(Some(0),seq![46u8,48,48,48,48,48,48,48,48,48,49],Bound::Parsed(0,digit)));
    let ghost low = Bound::Parsed((-9223372036854775808000000) as i128,empty);
    let ghost high = Bound::Parsed(9223372036854775807000000,empty);
    assert(filters::milliseconds(low,Ok(Some(i64::MIN))));
    assert(filters::milliseconds(high,Ok(Some(i64::MAX))));
    assert(filters::milliseconds(Bound::Parsed(9223372036854775807000000,digit),Err(TimeError::Format)));
    assert(filters::ordered_bounds(low,high,Ok((Some(i64::MIN),Some(i64::MAX)))));
    assert(filters::ordered_bounds(high,high,Err(TimeError::Order)));
    assert(filters::ordered_bounds(Bound::Invalid,low,Err(TimeError::Format)));
    assert(filters::ordered_bounds(Bound::Missing,Bound::Missing,Ok((None,None))));
}

pub fn retention_limits() {
    assert(filters::whole_days(0,0,None) && filters::whole_days(86399,0,None));
    assert(filters::whole_days(86400,0,Some(1)) && filters::whole_days(86400,1,None));
    assert(filters::whole_days(86401,0,None));
    assert(filters::whole_days(371085174288000,0,Some(4294967295)));
    assert(filters::whole_days(371085174374400,0,None));
    assert(filters::retained(Some(1),Some(0),Ok((Some(0),None)),Some((1,false))));
    assert(filters::retained(Some(1),Some(0),Ok((None,Some(0))),Some((1,true))));
    assert(filters::retained(Some(1),Some(0),Ok((None,Some(1))),Some((1,false))));
    assert(filters::retained(Some(1),Some(0),Err(TimeError::Order),None));
    assert(filters::retained(None,Some(0),Ok((None,None)),None));
}

pub fn query_limits() {
    let ghost last = Text{bytes:256,trimmed:true,control:false};
    let ghost long = Text{bytes:257,trimmed:true,control:false};
    let ghost empty = Text{bytes:0,trimmed:true,control:false};
    let ghost one = Text{bytes:1,trimmed:true,control:false};
    let ghost ctrl = Text{bytes:1,trimmed:true,control:true};
    let ghost padded = Text{bytes:1,trimmed:false,control:false};
    assert(filters::query_result(true,Some(last),200,None,Ok(()),Ok(())));
    assert(filters::query_result(true,Some(one),1,None,Ok(()),Ok(())));
    assert(filters::query_result(true,Some(long),200,None,Ok(()),Err(QueryError::Actor)));
    assert(filters::query_result(true,Some(empty),0,None,Err(TimeError::Format),Err(QueryError::Actor)));
    assert(filters::query_result(true,Some(ctrl),1,None,Ok(()),Err(QueryError::Actor)));
    assert(filters::query_result(true,Some(padded),1,None,Ok(()),Err(QueryError::Actor)));
    assert(filters::query_result(false,Some(ctrl),1,None,Ok(()),Ok(())));
    assert(filters::query_result(false,None,0,None,Ok(()),Err(QueryError::Limit)));
    assert(filters::query_result(false,None,201,None,Ok(()),Err(QueryError::Limit)));
    assert(filters::query_result(false,None,200,None,Err(TimeError::Order),Err(QueryError::Time(TimeError::Order))));
    let ghost good = seq![49u8, 58, 49];
    assert(filters::first_colon(good, 1));
    assert(filters::all_digits(good, 0, 1));
    assert(filters::decimal_value(good, 0, 1) == 1) by(compute);
    assert(filters::valid_cursor(good, true));
    assert(filters::valid_cursor(seq![49u8, 58], false));
    let ghost full = Seq::new(256, |i:int| if i == 1 { 58u8 } else { 49u8 });
    assert(full[0] == 49 && full[1] == 58);
    assert(filters::first_colon(full, 1));
    assert(filters::all_digits(full, 0, 1));
    reveal_with_fuel(filters::decimal_value, 2);
    assert(filters::decimal_value(full, 0, 1) == 1);
    assert(filters::valid_cursor(full,true) && filters::valid_cursor(full.push(49),false));
}

proof fn signed_cursor_magnitudes() {
    // Decimal interpretation is independent of the runtime accumulator limit.
    let hi = seq![57u8,50,50,51,51,55,50,48,51,54,56,53,52,55,55,53,56,48,55];
    let overflow = hi.update(18, 56);
    let underflow = hi.update(18, 57);
    assert(filters::decimal_value(hi, 0, 19) == 9223372036854775807) by(compute);
    assert(filters::decimal_value(overflow, 0, 19) == 9223372036854775808) by(compute);
    assert(filters::decimal_value(underflow, 0, 19) == 9223372036854775809) by(compute);
}
}

verus! {
// Witnesses for all three searches rule out an unconstrained tail.
proof fn dot_exists(s: Seq<u8>, i: int) -> (d: int)
    requires 0 <= i <= s.len(), forall|j:int| 0 <= j < i ==> s[j] != 46
    ensures filters::first_dot(s,d)
    decreases s.len() - i
{
    if i == s.len() || s[i] == 46 { i } else { dot_exists(s,i+1) }
}

proof fn zone_exists(s: Seq<u8>, d: int, i: int) -> (z: int)
    requires 0 <= d < i <= s.len(), forall|j:int| d < j < i ==> !filters::marker(#[trigger] s[j])
    ensures filters::first_zone(s,d,z)
    decreases s.len() - i
{
    if i == s.len() || filters::marker(s[i]) { i } else { zone_exists(s,d,i+1) }
}

proof fn end_exists(s: Seq<u8>, start: int, z: int, i: int) -> (e: int)
    requires 0 <= start <= i <= z <= s.len(), forall|j:int| i <= j < z ==> s[j] == 48
    ensures filters::significant(s,start,z,e)
    decreases i - start
{
    if i == start || s[i-1] != 48 { i } else { end_exists(s,start,z,i-1) }
}

proof fn unique_tail(s: Seq<u8>, a: Seq<u8>, b: Seq<u8>)
    requires filters::tail_of(s, a), filters::tail_of(s, b)
    ensures a == b
{
    let d = dot_exists(s,0);
    if d + 10 >= s.len() {
        assert(a =~= b);
    } else {
        let z = zone_exists(s,d,d+1);
        if z <= d + 10 {
            assert(a =~= b);
        } else {
            let e = end_exists(s,d+10,z,z);
            assert(a == s.subrange(d+10,e) && b == a);
        }
    }
}
}
