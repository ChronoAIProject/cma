use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::{
    desktop_evidence_clock, desktop_lease_authority, desktop_lease_clear, desktop_lease_expiry, desktop_lease_identity, desktop_lease_milliseconds, desktop_lease_shape, desktop_query_readiness, desktop_row_refusal, desktop_scan_row, ObservedVersion,
};
use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::{
    desktop_query_readiness_rule,
    desktop_query_session_answer,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn check_desktop_lease_field_list() {
        use cma_core_store::sandbox_storage::desktop_lease_evidence::rules::{desktop_lease_shape_from_fields, LeaseShape};
        let empty = desktop_lease_shape_from_fields(ObservedVersion::Missing, 1, Some(3), &[]);
        let one = desktop_lease_shape_from_fields(ObservedVersion::Integer(1), 1, None, &[true]);
        let ordinary = desktop_lease_shape_from_fields(ObservedVersion::Integer(1), 1, None, &[false, false]);
        let tail = desktop_lease_shape_from_fields(ObservedVersion::Missing, 1, Some(3), &[false, false, true]);
        let head = desktop_lease_shape_from_fields(ObservedVersion::Missing, 1, Some(3), &[true, false, false]);
        assert(empty is Legacy && one is Exclusive && ordinary is Legacy && tail is Invalid && head is Invalid); // checks desktop_lease_shape_from_fields_rule with desktop_lease_evidence_client::check_desktop_lease_field_list in desktop_lease_evidence::preserves_legacy_shape_and_current_version
    }

    pub fn linked_desktop_lease_authority(runtime: &str, boot: Option<&str>, epoch: i64, issued: i64, expires: i64) {
        let actual = desktop_lease_authority(Some(runtime), Some(boot), Some(epoch), Some(issued), Some(expires));
        let legacy_boot = desktop_lease_authority(Some("runtime"), Some(None), Some(0), Some(3), Some(5));
        let missing_boot = desktop_lease_authority(Some("runtime"), None, Some(1), Some(3), Some(5));
        let missing_clock = desktop_lease_authority(Some("runtime"), Some(None), Some(1), Some(3), None);
        let negative = desktop_lease_authority(Some("runtime"), Some(None), Some(-1), Some(3), Some(5));
        let ghost exact =
            (epoch < 0 ==> actual is None)
            && (epoch >= 0 ==> (&actual matches Some(fields) && fields.runtime == runtime
                && fields.boot == boot && fields.epoch == epoch as u64
                && fields.issued == issued && fields.expires == expires))
            && (&legacy_boot matches Some(fields) && fields.boot is None && fields.epoch == 0)
            && missing_boot is None && missing_clock is None && negative is None;
        assert(exact); // checks desktop_lease_authority_rule with desktop_lease_evidence_client::linked_desktop_lease_authority in desktop_lease_evidence::retained_authority_requires_all_five_fields
    }

    pub fn linked_desktop_identity(expected: &str, parent: Option<&str>, session: Option<&str>) {
        let actual = desktop_lease_identity(expected, parent, session);
        let accepted = desktop_lease_identity("sandbox", Some("sandbox"), Some("x"));
        let wrong_parent = desktop_lease_identity("sandbox", Some("foreign"), Some("x"));
        let blank = desktop_lease_identity("sandbox", Some("sandbox"), Some(""));
        proof {
            reveal_strlit("x");
            assert("x"@ =~= seq!['x']);
            assert(vstd::utf8::encode_utf8(seq!['x']).len() == 1) by (compute);
            assert(!'x'.is_whitespace());
            assert(exists|i: int| 0 <= i < "x"@.len() && !(#[trigger] "x"@[i]).is_whitespace()) by {
                assert(!"x"@[0].is_whitespace());
            }
            reveal_strlit("sandbox");
            reveal_strlit("foreign");
            reveal_strlit("");
            // The conditions are stated for the value that is passed, so the check does not search for them.
            assert("x".spec_bytes() == vstd::utf8::encode_utf8("x"@));
            let named: Option<&str> = Some("x");
            assert(named matches Some(name) && name@ == "x"@);
            assert(named matches Some(name) && name.spec_bytes().len() <= 128);
            assert(named matches Some(name)
                && exists|i: int| 0 <= i < name@.len() && !(#[trigger] name@[i]).is_whitespace());
            assert("foreign"@[0] != "sandbox"@[0]);
            assert(""@.len() == 0);
        }
        let ghost exact =
            (actual ==> (parent matches Some(id) && id@ == expected@))
            && accepted && !wrong_parent && !blank;
        assert(exact); // checks desktop_identity_rule with desktop_lease_evidence_client::linked_desktop_identity in desktop_lease_evidence::requires_exact_parent_and_bounded_nonblank_session
    }

    pub fn linked_desktop_scan_row(seen: i64) {
        let actual = desktop_scan_row(seen);
        let first = desktop_scan_row(0);
        let last = desktop_scan_row(63);
        let overflow = desktop_scan_row(64);
        let ghost exact =
            ((actual is None) <==> seen >= 64)
            && first == Some(1) && last == Some(64) && (overflow is None);
        assert(exact); // checks desktop_scan_row_rule with desktop_lease_evidence_client::linked_desktop_scan_row in desktop_lease_evidence::stops_before_decoding_the_first_excess_row
    }

    pub fn linked_desktop_lease_shape(width: i64, exclusive: bool) {
        let versioned = desktop_lease_shape(ObservedVersion::Integer(width), 1, None, exclusive);
        let old = desktop_lease_shape(ObservedVersion::Missing, 1, Some(3), false);
        let wrong_version = desktop_lease_shape(ObservedVersion::Integer(2), 1, Some(3), false);
        let unversioned_exclusive = desktop_lease_shape(ObservedVersion::Missing, 1, Some(3), true);
        let ghost literal =
            ((versioned is Exclusive) <==> (width == 1 && exclusive))
            && (old is Legacy) && (wrong_version is Invalid) && (unversioned_exclusive is Invalid);
        assert(literal); // checks desktop_lease_shape_rule with desktop_lease_evidence_client::linked_desktop_lease_shape in desktop_lease_evidence::preserves_legacy_shape_and_current_version
    }

    pub fn linked_desktop_lease_expiry(expiry: i64, observed_at: i64, database_now: i64) {
        let old = desktop_lease_expiry(expiry, observed_at, database_now, None);
        let exact = desktop_lease_expiry(20, 20, 20, Some((10, 20)));
        let future_issue = desktop_lease_expiry(20, 25, 20, Some((21, 20)));
        let unequal = desktop_lease_expiry(20, 25, 20, Some((10, 19)));
        let slow_database = desktop_lease_expiry(20, 25, 19, None);
        let ghost literal =
            ((old == Some(true)) <==> (expiry <= observed_at && expiry <= database_now))
            && exact == Some(true) && (future_issue is None) && (unequal is None)
            && slow_database == Some(false);
        assert(literal); // checks desktop_lease_expiry_rule with desktop_lease_evidence_client::linked_desktop_lease_expiry in desktop_lease_evidence::requires_both_clocks_before_retirement_or_pause
    }

    pub fn linked_desktop_lease_milliseconds(seconds: u64) {
        let converted = desktop_lease_milliseconds(seconds);
        let last = desktop_lease_milliseconds(9_223_372_036_854_775);
        let first_overflow = desktop_lease_milliseconds(9_223_372_036_854_776);
        let ghost literal =
            (converted matches Some(millis) ==> millis as int == seconds as int * 1000)
            && last == Some(9_223_372_036_854_775_000)
            && (first_overflow is None);
        assert(literal); // checks desktop_lease_milliseconds_rule with desktop_lease_evidence_client::linked_desktop_lease_milliseconds in desktop_lease_evidence::keeps_the_signed_millisecond_limit
    }

    pub fn linked_desktop_lease_clear(observed: Option<u64>) {
        let allowed = desktop_lease_clear(observed);
        let none = desktop_lease_clear::<u64>(None);
        let live = desktop_lease_clear(Some(13u64));
        assert(allowed == (observed is None) && none && !live); // checks desktop_lease_clear_rule with desktop_lease_evidence_client::linked_desktop_lease_clear in desktop_lease_evidence::desktop_evidence_clears_only_without_a_refusal
    }

    pub fn linked_desktop_evidence_clock(last: &str, candidate: &str)
        requires last.spec_bytes() == seq![57u8,57,57,57,45,49,50,45,51,49,84,50,51,58,53,57,58,53,57,90],
    {
        let latest = desktop_evidence_clock(last);
        let observed = desktop_evidence_clock(candidate);
        let empty = desktop_evidence_clock("");
        proof {
            reveal_strlit("");
            assert(""@ =~= seq![]);
            assert(vstd::utf8::encode_utf8(seq![]) =~= seq![]) by (compute);
            assert("".spec_bytes().len() == 0);
            // The fields of the last valid text are written out, so the check does not search for them.
            let text = last.spec_bytes();
            assert(text.subrange(0, 4) =~= seq![57u8, 57, 57, 57]);
            assert(text.subrange(5, 7) =~= seq![49u8, 50]);
            assert(text.subrange(8, 10) =~= seq![51u8, 49]);
            assert(text.subrange(11, 13) =~= seq![50u8, 51]);
            assert(text.subrange(14, 16) =~= seq![53u8, 57]);
            assert(text.subrange(17, 19) =~= seq![53u8, 57]);
        }
        let ghost exact = latest == Some(253_402_300_799_000i64)
            && empty is None
            && (candidate.spec_bytes().len() != 20 ==> observed is None)
            && (observed matches Some(millis) ==> millis >= 0 && millis % 1000 == 0);
        assert(exact); // checks desktop_evidence_clock_rule with desktop_lease_evidence_client::linked_desktop_evidence_clock in desktop_lease_evidence::source_clock_validates_utc_and_preserves_exact_milliseconds
    }

    pub fn linked_desktop_query_readiness(now: i64, invalid: u32, open: u32) {
        let missed = desktop_query_readiness(None,
            || -> (value: bool) requires false, ensures value, { true }, invalid, open);
        let occupied = || -> (value: bool) ensures value { true };
        let free = || -> (value: bool) ensures !value { false };
        proof {
            assert(occupied.ensures((), true));
            assert(free.ensures((), false));
            assert forall |first: bool, second: bool|
                #[trigger] occupied.ensures((), first) && #[trigger] occupied.ensures((), second)
                implies first == second by {}
            assert forall |first: bool, second: bool|
                #[trigger] free.ensures((), first) && #[trigger] free.ensures((), second)
                implies first == second by {}
        }
        let held = desktop_query_readiness(Some(29), occupied, invalid, open);
        let ready = desktop_query_readiness(Some(now), free, invalid, open);
        let vague = || -> (value: bool) ensures true { true };
        proof {
            assert(vague.ensures((), true) && vague.ensures((), false));
            assert(!desktop_query_session_answer(Some(now), vague));
        }
        assert(missed == Err(invalid) && held == Err(open) && ready == Ok(now)); // checks desktop_query_readiness_rule with desktop_lease_evidence_client::linked_desktop_query_readiness in desktop_lease_evidence::rejects_an_invalid_clock_before_observing_local_sessions
    }

    pub fn linked_desktop_row_refusal(expired: Option<bool>, live: u32, unclear: u32) {
        let classified = desktop_row_refusal(expired, live, unclear);
        let cleared = desktop_row_refusal(Some(true), 13u32, 17u32);
        let held = desktop_row_refusal(Some(false), 13u32, 17u32);
        let missing = desktop_row_refusal(None, 13u32, 17u32);
        let ghost exact = ((classified is None) <==> expired == Some(true))
            && (expired == Some(false) ==> classified == Some(live))
            && (expired is None ==> classified == Some(unclear))
            && cleared is None && held == Some(13) && missing == Some(17);
        assert(exact); // checks desktop_row_refusal_rule with desktop_lease_evidence_client::linked_desktop_row_refusal in desktop_lease_evidence::only_an_expired_row_allows_the_scan_to_continue
    }

    /// The reached observations determine a single result.
    proof fn desktop_query_has_one_answer<E, R: FnOnce() -> bool>(
        clock: Option<i64>, local: R, invalid: E, open: E,
        one: Result<i64, E>, other: Result<i64, E>,
    )
        requires
            desktop_query_session_answer(clock, local),
            desktop_query_readiness_rule(clock, local, invalid, open, one),
            desktop_query_readiness_rule(clock, local, invalid, open, other),
        ensures one == other,
    {
    }
}
