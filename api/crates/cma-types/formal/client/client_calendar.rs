use cma_types::clock::checked as cal;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_first_day(y: i64)
    requires 0 <= y <= 600000000000
{
    let r = cal::first_day(y);
    let ghost n = y - 1;
    assert(r == 365*n + n/4 + n/400 - n/100); // checks year_start as core_first_day with check_first_day in checks::basics::utc_seconds_and_calendar
}

pub fn check_offset(y: i64, m: u32)
    requires 0 <= y <= 600000000000, 1 <= m <= 12
{
    let start = cal::offset(y,m);
    let end = cal::offset(y,m+1);
    assert(end - start == cal::month_length(y as int,m as int)); // checks month_start as core_offset with check_offset in checks::basics::utc_seconds_and_calendar
    assert(m == 1 ==> start == 0);
    assert(m == 12 ==> end == (if cal::leap(y as int) {366int} else {365int}));
}

pub fn check_days_from_civil(y: i64, m: u32, d: u32)
    requires 0 <= y <= 9999, 1 <= m <= 12, 1 <= d <= 99
{
    let z = cal::days_from_civil(y,m,d);
    assert(z + 719162 == cal::before_year(y as int) + cal::preceding(y as int,m as int) + d - 1); // checks day_number as core_days_from_civil with check_days_from_civil in checks::basics::utc_seconds_and_calendar
}

pub fn check_civil_from_days(z: i64)
    requires 0 <= z <= 213503982334601
{
    let (y, m, d) = cal::civil_from_days(z);
    assert(1970 <= y && 1 <= m <= 12 && 1 <= d <= 31); // checks civil_date as core_civil_from_days with check_civil_from_days in checks::basics::utc_seconds_and_calendar
    if y <= 9999 {
        let back = cal::days_from_civil(y,m,d);
        assert(back == z);
    }
}

pub fn check_utc(n: u64) {
    let (y,m,d,h,min,s) = cal::utc(Some(n));
    assert(n == 86400 * cal::day_index(y as int,m as int,d as int) + (h*60+min)*60+s); // checks utc_fields as core_utc with check_utc in checks::basics::utc_seconds_and_calendar
    assert(h < 24 && min < 60 && s < 60);
    let (_,_,_,h,min,s) = cal::utc(None);
    assert(h == 0 && min == 0 && s == 0);
}

pub fn check_digits(a: u8, b: u8) {
    let pair = cal::digits(&[a,b]);
    assert(pair.is_some() == (48 <= a <= 57 && 48 <= b <= 57)); // checks decimal as core_digits with check_digits in checks::basics::utc_seconds_and_calendar
    assert(pair.is_some() ==> pair->Some_0 == a*10 + b - 528);
}

pub fn check_parse_utc() {
    let end = cal::parse_utc(&[b'9',b'9',b'9',b'9',b'-',b'1',b'2',b'-',b'3',b'1',b'T',b'2',b'3',b':',b'5',b'9',b':',b'5',b'9',b'Z']);
    let early = cal::parse_utc(&[b'1',b'9',b'6',b'9',b'-',b'1',b'2',b'-',b'3',b'1',b'T',b'2',b'3',b':',b'5',b'9',b':',b'5',b'9',b'Z']);
    let bad = cal::parse_utc(&[b'2',b'1',b'0',b'0',b'-',b'0',b'2',b'-',b'2',b'9',b'T',b'0',b'0',b':',b'0',b'0',b':',b'0',b'0',b'Z']);
    assert(end == Some(253402300799u64)); // checks timestamp as core_parse_utc with check_parse_utc in checks::basics::utc_seconds_and_calendar
    assert(early.is_none() && bad.is_none());
}


pub fn calendar_limits() {
    assert(cal::year_start(0, (-366) as i64) && cal::year_start(1, 0));
    assert(cal::month_start(2000, 3, 60) && cal::month_start(2100, 3, 59));
    assert(cal::day_number(0, 1, 1, (-719528) as i64));
    assert(cal::day_number(1969, 12, 31, (-1) as i64) && cal::day_number(1970, 1, 1, 0));
    assert(cal::day_number(9999, 12, 99, 2932964));
    assert(cal::civil_date(0, (1970,1,1)));
    assert(cal::civil_date(19782, (2024,2,29)));
    assert(!cal::civil_date(19783, (2024,2,30)));
    assert(cal::utc_fields(None, (1970,1,1,0,0,0)));
    assert(cal::utc_fields(Some(86399), (1970,1,1,23,59,59)));
    assert(cal::utc_fields(Some(86400), (1970,1,2,0,0,0)));
    assert(cal::utc_fields(Some(u64::MAX), (584554051223,11,9,7,0,15)));
    assert(cal::decimal(seq![], Some(0)));
    assert(cal::decimal(seq![48u8,57u8], Some(9)));
    assert(cal::decimal(seq![57u8,57u8,57u8,57u8], Some(9999)));
    assert(cal::decimal(seq![47u8], None) && cal::decimal(seq![58u8], None));
    assert(!cal::decimal(seq![57u8], None));
    assert(cal::timestamp(seq![b'1',b'9',b'7',b'0',b'-',b'0',b'1',b'-',b'0',b'1',b'T',b'0',b'0',b':',b'0',b'0',b':',b'0',b'0',b'Z'], Some(0)));
    assert(cal::timestamp(seq![b'9',b'9',b'9',b'9',b'-',b'1',b'2',b'-',b'3',b'1',b'T',b'2',b'3',b':',b'5',b'9',b':',b'5',b'9',b'Z'], Some(253402300799)));
    assert(cal::timestamp(seq![b'9',b'9',b'9',b'9',b'-',b'1',b'2',b'-',b'3',b'1',b'T',b'2',b'3',b':',b'5',b'9',b':',b'6',b'0',b'Z'], None));
    assert(cal::timestamp(seq![b'1',b'9',b'7',b'0',b'-',b'0',b'1',b'-',b'0',b'1',b't',b'0',b'0',b':',b'0',b'0',b':',b'0',b'0',b'Z'], None));
    assert(cal::timestamp(seq![b'1',b'9',b'7',b'0',b'-',b'0',b'1',b'-',b'0',b'1',b'T',b'0',b'0',b':',b'0',b'0',b':',b'0',b'0',b'z'], None));
    assert(cal::timestamp(seq![b'1',b'9',b'7',b'0',b'-',b'0',b'1',b'-',b'0',b'1',b'T',b'0',b'0',b':',b'0',b'0',b':',b'0',b'0',b'Z',b' '], None));
    assert(cal::timestamp(seq![b'2',b'0',b'0',b'0',b'-',b'0',b'2',b'-',b'2',b'9',b'T',b'0',b'0',b':',b'0',b'0',b':',b'0',b'0',b'Z'], Some(951782400)));
    assert(cal::timestamp(seq![b'2',b'1',b'0',b'0',b'-',b'0',b'2',b'-',b'2',b'9',b'T',b'0',b'0',b':',b'0',b'0',b':',b'0',b'0',b'Z'], None));
}
}

verus! {
// Count the leap day separately so the solver need not combine the
// three divisions with the cases for month lengths.
proof fn year_length(y: int)
    ensures cal::before_year(y+1) - cal::before_year(y) == cal::preceding(y,13)
{
    assert(y / 4 - (y-1) / 4 == (if y % 4 == 0 { 1int } else { 0 })) by(nonlinear_arith);
    assert(y / 100 - (y-1) / 100 == (if y % 100 == 0 { 1int } else { 0 })) by(nonlinear_arith);
    assert(y / 400 - (y-1) / 400 == (if y % 400 == 0 { 1int } else { 0 })) by(nonlinear_arith);
    assert(y % 400 == 0 ==> y % 100 == 0) by(nonlinear_arith);
    assert(y % 100 == 0 ==> y % 4 == 0) by(nonlinear_arith);
}

// A valid date lies in exactly one half-open year and one half-open month.
proof fn calendar_partition(y: int, m: int, d: int)
    requires 1 <= m <= 12, 1 <= d <= cal::month_length(y,m)
    ensures
        cal::before_year(y) <= cal::day_index(y,m,d) + 719162 < cal::before_year(y+1),
        cal::preceding(y,m) <= cal::preceding(y,m) + d - 1 < cal::preceding(y,m+1)
{
    year_length(y);
    assert(cal::preceding(y,m+1) <= cal::preceding(y,13));
    assert(cal::preceding(y,m) + cal::month_length(y,m) == cal::preceding(y,m+1));
}

proof fn later_year(a: int, b: int)
    requires a < b
    ensures cal::before_year(a+1) <= cal::before_year(b)
{
    assert(a / 100 + (b - 1 - a) >= (b - 1) / 100);
}

proof fn later_month(y: int, a: int, b: int)
    requires 1 <= a < b <= 12
    ensures cal::preceding(y,a+1) <= cal::preceding(y,b)
{}

pub fn check_date_inverse(y: i64, m: u32, d: u32)
    requires 1970 <= y <= 9999, 1 <= m <= 12, 1 <= d <= cal::month_length(y as int,m as int)
{
    let z = cal::days_from_civil(y,m,d);
    assert(0 <= z <= 2932896);
    let (yy,mm,dd) = cal::civil_from_days(z);
    proof {
        calendar_partition(y as int,m as int,d as int);
        calendar_partition(yy as int,mm as int,dd as int);
        if y < yy { later_year(y as int,yy as int); }
        if yy < y { later_year(yy as int,y as int); }
        assert(yy == y);
        if m < mm { later_month(y as int,m as int,mm as int); }
        if mm < m { later_month(y as int,mm as int,m as int); }
        assert(mm == m && dd == d);
    }
}

pub fn check_utc_text_result(stamp: &str)
    requires stamp.spec_bytes() == seq![57u8,57,57,57,45,49,50,45,51,49,84,50,51,58,53,57,58,53,57,90],
{
    let last = cma_types::seconds_from_rfc3339(stamp);
    assert(last == Some(253402300799u64)); // checks utc_text_result with check_utc_text_result in checks::basics::utc_seconds_and_calendar
}
}
