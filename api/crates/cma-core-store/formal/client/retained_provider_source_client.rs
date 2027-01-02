use cma_core_store::retained_provider_readback::{
    revive_forward_replay::revive_forward_readback_matches,
    rules::*,
    source_rules::*,
};
use vstd::prelude::*;

verus! {

pub fn fingerprints_keep_scope_order_and_generation(reaches: Vec<u8>)
    requires reaches@ =~= seq![9u8, 3u8, 9u8],
{
    let fields = credential_scope_digest_input(&11u64, reaches, Some(&23u64), 41);
    assert(fields.0 == &11u64 && fields.1@ =~= seq![9u8, 3u8, 9u8] && fields.2 == Some(&23u64) && fields.3 == 41); // checks credential_scope_digest_input_result with retained_provider_source_client::fingerprints_keep_scope_order_and_generation in retained_provider_readback::renewal_fingerprint_uses_the_exact_original_scope_tuple
}

fn read_other_image(_: ()) -> (image: Result<&'static str, u8>)
    ensures image == Ok("different"),
{
    Ok("different")
}

fn read_retained_image(_: ()) -> (image: Result<&'static str, u8>)
    ensures image == Ok("recorded"),
{
    Ok("recorded")
}

fn reject_image(_: ()) -> (image: Result<&'static str, u8>)
    ensures image == Err(18),
{
    Err(18)
}

pub fn keeps_only_the_original_source() {
    proof {
        assert(read_retained_image.ensures(((),), Ok("recorded")));
        assert(read_other_image.ensures(((),), Ok("different")));
        assert(reject_image.ensures(((),), Err(18u8)));
        assert(one_provider_answer(read_retained_image, ()));
        assert(one_provider_answer(read_other_image, ()));
        assert(one_provider_answer(reject_image, ()));
    }
    let absent = qualify_verified_revive_source(None::<(u8, &str)>, read_retained_image, 29u8);
    let exact = qualify_verified_revive_source(Some((41u8, "recorded")), read_retained_image, 29u8);
    let different = qualify_verified_revive_source(Some((41u8, "recorded")), read_other_image, 29u8);
    let unreadable = qualify_verified_revive_source(Some((41u8, "recorded")), reject_image, 29u8);
    assert(absent == Err(29u8) && exact == Ok(41u8) && different == Err(29u8) && unreadable == Err(29u8)); // checks verified_revive_source_result with retained_provider_source_client::keeps_only_the_original_source in retained_provider_readback::verified_revive_source_returns_only_the_original_binding
}

proof fn verified_revive_source_has_one_answer<'a, Source, ImageError, Error, Read: FnOnce(()) -> Result<&'a str, ImageError>>(
    source: Option<(Source, &'a str)>, read_image: Read, unverified: &Error,
    one: &Result<Source, Error>, other: &Result<Source, Error>,
)
    requires
        source.is_some() ==> one_provider_answer(read_image, ()),
        verified_revive_source_result(source, read_image, unverified, one),
        verified_revive_source_result(source, read_image, unverified, other),
    ensures *one == *other,
{
}

fn decode_permit(document: u8) -> (result: Result<u8, u8>)
    ensures result == if document == 11 { Ok(47) } else if document == 12 { Ok(48) } else { Err(31) },
{
    if document == 11 { Ok(47) } else if document == 12 { Ok(48) } else { Err(31) }
}

fn check_permit(permit: &u8) -> (result: Result<(), u8>)
    ensures result == if *permit == 47 { Ok(()) } else { Err(32) },
{
    if *permit == 47 { Ok(()) } else { Err(32) }
}

pub fn returns_the_verified_permit_or_first_refusal() {
    proof {
        assert(check_permit.ensures((&47u8,), Ok(())));
        assert(check_permit.ensures((&48u8,), Err(32u8)));
        assert(one_provider_answer(check_permit, &47u8));
        assert(one_provider_answer(check_permit, &48u8));
    }
    let corrupt = qualify_forward_provider_permit(Err(31u8), check_permit);
    let foreign = qualify_forward_provider_permit(Ok(48u8), check_permit);
    let accepted = qualify_forward_provider_permit(Ok(47u8), check_permit);
    assert(corrupt == Err(31u8) && foreign == Err(32u8) && accepted == Ok(47u8)); // checks forward_provider_permit_result with retained_provider_source_client::returns_the_verified_permit_or_first_refusal in retained_provider_readback::retained_forward_permit_binds_provider_authority
}

proof fn forward_provider_permit_has_one_answer<Permit, Error, Verify: FnOnce(&Permit) -> Result<(), Error>>(
    decoded: &Result<Permit, Error>, verify: Verify,
    one: &Result<Permit, Error>, other: &Result<Permit, Error>,
)
    requires
        *decoded matches Ok(permit) ==> one_provider_answer(verify, &permit),
        forward_provider_permit_result(decoded, verify, one),
        forward_provider_permit_result(decoded, verify, other),
    ensures *one == *other,
{
}

pub fn decoder_keeps_the_exact_readable_document_result() {
    proof {
        assert(decode_permit.ensures((11u8,), Ok(47u8)));
        assert(decode_permit.ensures((13u8,), Err(31u8)));
        assert(one_provider_answer(decode_permit, 11u8));
        assert(one_provider_answer(decode_permit, 13u8));
    }
    let missing = decode_forward_permit_observation(Err(9u8), 33u8, decode_permit);
    let corrupt = decode_forward_permit_observation(Ok::<_, u8>(13u8), 33u8, decode_permit);
    let exact = decode_forward_permit_observation(Ok::<_, u8>(11u8), 33u8, decode_permit);
    assert(missing == Err(33u8) && corrupt == Err(31u8) && exact == Ok(47u8)); // checks decoded_forward_provider_permit_result with retained_provider_source_client::decoder_keeps_the_exact_readable_document_result in retained_provider_readback::retained_forward_permit_binds_provider_authority
}

proof fn decoded_forward_provider_permit_has_one_answer<Document, Permit, DocumentError, Error, Decode>(
    document: Result<Document, DocumentError>, missing: &Error, decode: Decode,
    one: &Result<Permit, Error>, other: &Result<Permit, Error>,
)
    where Decode: FnOnce(Document) -> Result<Permit, Error>,
    requires
        document matches Ok(readable) ==> one_provider_answer(decode, readable),
        decoded_forward_provider_permit_result(document, missing, decode, one),
        decoded_forward_provider_permit_result(document, missing, decode, other),
    ensures *one == *other,
{
}

pub fn forward_replay_binds_two_readable_digests() {
    let expected = ("dispatch", "receipt");
    let exact = revive_forward_readback_matches::<u8, u8>((Ok("dispatch"), Ok("receipt")), expected);
    let missing_dispatch = revive_forward_readback_matches::<u8, u8>((Err(8), Ok("receipt")), expected);
    let missing_receipt = revive_forward_readback_matches::<u8, u8>((Ok("dispatch"), Err(9)), expected);
    let mismatched = revive_forward_readback_matches::<u8, u8>((Ok("dispatch"), Ok("other")), expected);
    assert(exact && !missing_dispatch && !missing_receipt && !mismatched); // checks revive_forward_readback_result with retained_provider_source_client::forward_replay_binds_two_readable_digests in revive_forward_replay::the_forward_replay_needs_both_scalar_digests
}

fn decode_renewal(value: u64) -> (decoded: Result<(u64, String), u8>)
    ensures value == 3 ==> decoded == Err(14),
        value != 3 ==> (decoded matches Ok((generation, text)) && generation == value && text@ == Seq::<char>::empty()),
{
    if value == 3 { Err(14) } else { Ok((value, String::new())) }
}

fn exact_scope(_: ()) -> (scope: Result<String, u8>)
    ensures scope matches Ok(text) && text@ == Seq::<char>::empty(),
{
    Ok(String::new())
}

fn scope_refusal(_: ()) -> (scope: Result<String, u8>)
    ensures scope == Err(89),
{
    Err(89)
}

pub fn new_renewal_names_the_next_generation_and_scope() {
    let empty = String::new();
    proof {
        assert(exact_scope.ensures(((),), Ok(empty)));
        assert(scope_refusal.ensures(((),), Err(89u8)));
        assert(one_renewal_scope_answer(exact_scope));
        assert(one_renewal_scope_answer(scope_refusal));
    }
    let exhausted = qualify_next_renewal_and_scope(u64::MAX, 15u8, scope_refusal);
    let refused = qualify_next_renewal_and_scope(7, 15u8, scope_refusal);
    let exact = qualify_next_renewal_and_scope(7, 15u8, exact_scope);
    assert(exhausted == Err(15u8) && refused == Err(89u8) && (exact matches Ok((generation, digest)) && generation == 8 && digest@ == Seq::<char>::empty())); // checks next_renewal_and_scope_result with retained_provider_source_client::new_renewal_names_the_next_generation_and_scope in retained_provider_readback::a_renewal_names_the_exact_successor_generation
}

proof fn next_renewal_and_scope_has_one_answer<Error, Scope: FnOnce(()) -> Result<String, Error>>(
    current: u64, conflict: &Error, scope: Scope,
    one: &Result<(u64, String), Error>, other: &Result<(u64, String), Error>,
)
    requires
        current < u64::MAX ==> one_renewal_scope_answer(scope),
        next_renewal_and_scope_result(current, conflict, scope, one),
        next_renewal_and_scope_result(current, conflict, scope, other),
    ensures
        match (*one, *other) {
            (Ok((generation, digest)), Ok((same_generation, same_digest))) =>
                generation == same_generation && digest@ == same_digest@,
            _ => *one == *other,
        },
{
}

pub fn keeps_only_the_next_credential_and_exact_scope() {
    let empty = String::new();
    proof {
        assert(decode_renewal.ensures((3u64,), Err(14u8)));
        assert(scope_refusal.ensures(((),), Err(89u8)));
        assert(decode_renewal.ensures((8u64,), Ok((8u64, empty))));
        assert(decode_renewal.ensures((9u64,), Ok((9u64, empty))));
        assert(exact_scope.ensures(((),), Ok(empty)));
        assert(one_renewal_record_answer(decode_renewal, 3u64));
        assert(one_renewal_record_answer(decode_renewal, 8u64));
        assert(one_renewal_record_answer(decode_renewal, 9u64));
        assert(one_renewal_scope_answer(scope_refusal));
        assert(one_renewal_scope_answer(exact_scope));
    }
    let missing = qualify_admitted_renewal(RenewalColumn::Missing, 7, 15u8, decode_renewal, scope_refusal);
    let null = qualify_admitted_renewal(RenewalColumn::Null, 7, 15u8, decode_renewal, scope_refusal);
    let corrupt = qualify_admitted_renewal(RenewalColumn::Present(3u64), 7, 15u8, decode_renewal, scope_refusal);
    let later = qualify_admitted_renewal(RenewalColumn::Present(9u64), 7, 15u8, decode_renewal, scope_refusal);
    let scope_error = qualify_admitted_renewal(RenewalColumn::Present(8u64), 7, 15u8, decode_renewal, scope_refusal);
    let accepted = qualify_admitted_renewal(RenewalColumn::Present(8u64), 7, 15u8, decode_renewal, exact_scope);
    assert(missing == Ok(None) && null == Ok(None) && corrupt == Err(14u8) && later == Err(15u8) && scope_error == Err(89u8) && accepted == Ok(Some(8u64))); // checks admitted_renewal_result with retained_provider_source_client::keeps_only_the_next_credential_and_exact_scope in retained_provider_readback::admitted_renewal_keeps_the_record_and_scope_order
}

proof fn admitted_renewal_has_one_answer<Value, Error, Decode, Scope>(
    column: RenewalColumn<Value>, current: u64, conflict: &Error, decode: Decode, scope: Scope,
    one: &Result<Option<u64>, Error>, other: &Result<Option<u64>, Error>,
)
    where Decode: FnOnce(Value) -> Result<(u64, String), Error>,
          Scope: FnOnce(()) -> Result<String, Error>,
    requires
        renewal_questions(column, current, decode, scope),
        admitted_renewal_result(column, current, conflict, decode, scope, one),
        admitted_renewal_result(column, current, conflict, decode, scope, other),
    ensures *one == *other,
{
}

fn read_pause_home(_: ()) -> (result: Option<u8>)
    ensures result == Some(11),
{
    Some(11)
}

fn missing_pause_home(_: ()) -> (result: Option<u8>)
    ensures result is None,
{
    None
}

fn check_pause_home(home: u8) -> (result: Result<(), u8>)
    ensures result == if home == 11 { Ok(()) } else { Err(17) },
{
    if home == 11 { Ok(()) } else { Err(17) }
}

fn reject_pause_home(_: u8) -> (result: Result<(), u8>)
    ensures result == Err(17),
{
    Err(17)
}

spec fn pause_observation(values: (u8, u8)) -> RetainedPauseSource<'static> {
    RetainedPauseSource {
        runtime_id: if values.0 == 45 { "runtime" } else { "foreign" },
        boot_id: Some("boot"),
        home_identity: if values.1 == 11 { "home" } else { "foreign" },
        binding_generation: Some(8),
        generation_high_water: 8,
        runtime_image: "image",
        stored_image: Some("image"),
    }
}

fn observe_pause(values: (u8, u8)) -> (observed: RetainedPauseSource<'static>)
    ensures observed == pause_observation(values),
{
    RetainedPauseSource {
        runtime_id: if values.0 == 45 { "runtime" } else { "foreign" },
        boot_id: Some("boot"),
        home_identity: if values.1 == 11 { "home" } else { "foreign" },
        binding_generation: Some(8),
        generation_high_water: 8,
        runtime_image: "image",
        stored_image: Some("image"),
    }
}

pub fn pause_requires_home_before_original_runtime() {
    proof {
        assert(read_pause_home.ensures(((),), Some(11u8)));
        assert(missing_pause_home.ensures(((),), None));
        assert(check_pause_home.ensures((11u8,), Ok(())));
        assert(reject_pause_home.ensures((11u8,), Err(17u8)));
        assert(observe_pause.ensures(((45u8, 11u8),), pause_observation((45u8, 11u8))));
        assert(observe_pause.ensures(((46u8, 11u8),), pause_observation((46u8, 11u8))));
        assert(one_provider_answer(read_pause_home, ()));
        assert(one_provider_answer(missing_pause_home, ()));
        assert(one_provider_answer(check_pause_home, 11u8));
        assert(one_provider_answer(reject_pause_home, 11u8));
        assert(one_provider_answer(observe_pause, (45u8, 11u8)));
        assert(one_provider_answer(observe_pause, (46u8, 11u8)));
    }
    let requested = PauseReplayTarget { runtime_id: "runtime", boot_id: "boot", home_identity: "home", generation: 8 };
    let no_runtime = qualify_pause_provider_source(None::<u8>, &requested, 19u8, read_pause_home, check_pause_home, observe_pause);
    let no_home = qualify_pause_provider_source(Some(45u8), &requested, 19u8, missing_pause_home, check_pause_home, observe_pause);
    let invalid_home = qualify_pause_provider_source(Some(45u8), &requested, 19u8, read_pause_home, reject_pause_home, observe_pause);
    let foreign = qualify_pause_provider_source(Some(46u8), &requested, 19u8, read_pause_home, check_pause_home, observe_pause);
    let accepted = qualify_pause_provider_source(Some(45u8), &requested, 19u8, read_pause_home, check_pause_home, observe_pause);
    assert(no_runtime == Err(19u8) && no_home == Err(19u8) && invalid_home == Err(19u8) && foreign == Err(19u8) && accepted == Ok(45u8)); // checks pause_provider_source_result with retained_provider_source_client::pause_requires_home_before_original_runtime in retained_provider_readback::a_pause_source_needs_a_valid_retained_home
}

fn read_claimed_home(_: ()) -> (home: Option<u8>)
    ensures home == Some(13),
{
    Some(13)
}

fn read_controller(home: u8) -> (controller: Option<&'static str>)
    ensures controller == if home == 13 { Some("controller") } else { None },
{
    if home == 13 { Some("controller") } else { None }
}

spec fn original_claim() -> ProviderClaimVersion<'static> {
    ProviderClaimVersion { uid: "claim", resource_version: "version" }
}

fn read_claim(home: u8) -> (claim: Result<Option<ProviderClaimVersion<'static>>, u8>)
    ensures claim == Ok(if home == 13 { Some(original_claim()) } else { None }),
{
    if home == 13 {
        Ok(Some(ProviderClaimVersion { uid: "claim", resource_version: "version" }))
    } else {
        Ok(None)
    }
}

fn no_claim(_: u8) -> (claim: Result<Option<ProviderClaimVersion<'static>>, u8>)
    ensures claim == Ok(None),
{
    Ok(None)
}

fn invalid_claim(_: u8) -> (claim: Result<Option<ProviderClaimVersion<'static>>, u8>)
    ensures claim == Err(67u8),
{
    Err(67)
}

spec fn revive_observation(values: (u8, u8, &'static str, ProviderClaimVersion<'static>)) -> RetainedReviveSource<'static> {
    RetainedReviveSource {
        allocation_id: if values.0 == 41 { "allocation" } else { "other" },
        runtime_present: values.0 == 42,
        generation_high_water: 9,
        binding_generation: Some(8),
        home_source_generation: if values.1 == 11 { 8 } else { 6 },
        claim: values.3,
        controller_uid: values.2,
    }
}

fn observe_revive(values: (u8, u8, &'static str, ProviderClaimVersion<'static>)) -> (observed: RetainedReviveSource<'static>)
    ensures observed == revive_observation(values),
{
    RetainedReviveSource {
        allocation_id: if values.0 == 41 { "allocation" } else { "other" },
        runtime_present: values.0 == 42,
        generation_high_water: 9,
        binding_generation: Some(8),
        home_source_generation: if values.1 == 11 { 8 } else { 6 },
        claim: values.3,
        controller_uid: values.2,
    }
}

fn confirmed_quiescence(_: ()) -> (result: Result<(), u8>)
    ensures result == Ok(()),
{
    Ok(())
}

fn unconfirmed_quiescence(_: ()) -> (result: Result<(), u8>)
    ensures result == Err(80),
{
    Err(80)
}

pub fn revive_requires_original_source_and_quiescence() {
    let claim = ProviderClaimVersion { uid: "claim", resource_version: "version" };
    proof {
        let exact = (41u8, 11u8, "controller", claim);
        let foreign = (42u8, 11u8, "controller", claim);
        assert(read_pause_home.ensures(((),), Some(11u8)));
        assert(read_claimed_home.ensures(((),), Some(13u8)));
        assert(read_controller.ensures((13u8,), Some("controller")));
        assert(read_claim.ensures((13u8,), Ok(Some(claim))));
        assert(no_claim.ensures((13u8,), Ok(None)));
        assert(invalid_claim.ensures((13u8,), Err(67u8)));
        assert(observe_revive.ensures((exact,), revive_observation(exact)));
        assert(observe_revive.ensures((foreign,), revive_observation(foreign)));
        assert(confirmed_quiescence.ensures(((),), Ok(())));
        assert(unconfirmed_quiescence.ensures(((),), Err(80u8)));
        assert(check_pause_home.ensures((11u8,), Ok(())));
        assert(reject_pause_home.ensures((11u8,), Err(17u8)));
        assert(one_provider_answer(read_pause_home, ()));
        assert(one_provider_answer(read_claimed_home, ()));
        assert(one_provider_answer(read_controller, 13u8));
        assert(one_provider_answer(read_claim, 13u8));
        assert(one_provider_answer(no_claim, 13u8));
        assert(one_provider_answer(invalid_claim, 13u8));
        assert(one_provider_answer(observe_revive, exact));
        assert(one_provider_answer(observe_revive, foreign));
        assert(one_provider_answer(confirmed_quiescence, ()));
        assert(one_provider_answer(unconfirmed_quiescence, ()));
        assert(one_provider_answer(check_pause_home, 11u8));
        assert(one_provider_answer(reject_pause_home, 11u8));
    }
    let requested = ReviveAllocation { allocation_id: "allocation", generation: 9, claim: Some(claim), controller_uid: Some("controller") };
    let source = qualify_revive_provider_source(Err(47u8), &requested, 29u8, read_pause_home, read_claimed_home,
        read_controller, read_claim, observe_revive, check_pause_home, confirmed_quiescence);
    let missing = qualify_revive_provider_source(Ok(41u8), &requested, 29u8, read_pause_home, read_claimed_home,
        read_controller, no_claim, observe_revive, check_pause_home, confirmed_quiescence);
    let malformed = qualify_revive_provider_source(Ok(41u8), &requested, 29u8, read_pause_home, read_claimed_home,
        read_controller, invalid_claim, observe_revive, check_pause_home, confirmed_quiescence);
    let foreign = qualify_revive_provider_source(Ok(42u8), &requested, 29u8, read_pause_home, read_claimed_home,
        read_controller, read_claim, observe_revive, check_pause_home, confirmed_quiescence);
    let home = qualify_revive_provider_source(Ok(41u8), &requested, 29u8, read_pause_home, read_claimed_home,
        read_controller, read_claim, observe_revive, reject_pause_home, confirmed_quiescence);
    let unstopped = qualify_revive_provider_source(Ok(41u8), &requested, 29u8, read_pause_home, read_claimed_home,
        read_controller, read_claim, observe_revive, check_pause_home, unconfirmed_quiescence);
    let accepted = qualify_revive_provider_source(Ok(41u8), &requested, 29u8, read_pause_home, read_claimed_home,
        read_controller, read_claim, observe_revive, check_pause_home, confirmed_quiescence);
    proof {
        let actual = revive_observation((41u8, 11u8, "controller", claim));
        assert(revive_source_authority_rule(&actual, &requested, !actual.runtime_present));
        assert(eligible_revive_source(&actual, &requested));
        assert(revive_home_finality(11u8, &29u8, check_pause_home, confirmed_quiescence, &Ok(())));
    }
    assert(source == Err(47u8) && missing == Err(29u8) && malformed == Err(67u8) && foreign == Err(29u8) && home == Err(29u8) && unstopped == Err(29u8) && accepted.is_ok()); // checks revive_provider_source_result with retained_provider_source_client::revive_requires_original_source_and_quiescence in retained_provider_readback::a_revive_source_needs_a_retained_claim_and_a_valid_home
}

fn unlaunched(values: (u8, u8)) -> (answer: Result<bool, u8>)
    ensures if values.1 == 8 { answer == Err(53) }
        else { answer matches Ok(accepted) && accepted == (values == (7, 9)) },
{
    if values.1 == 8 { Err(53) } else { Ok(values.0 == 7 && values.1 == 9) }
}

fn decode_rollback_dispatch(dispatch: u8) -> (decoded: Result<u8, u8>)
    ensures decoded == if dispatch == 30 { Ok(40) } else { Err(14) },
{
    if dispatch == 30 { Ok(40) } else { Err(14) }
}

fn decode_rollback_permit(permit: u8) -> (decoded: Result<u8, u8>)
    ensures decoded == if permit == 50 { Ok(60) } else { Err(29) },
{
    if permit == 50 { Ok(60) } else { Err(29) }
}

fn accepted_rollback(values: (u8, u8, u8, u8)) -> (accepted: bool)
    ensures accepted == (values == (7, 9, 40, 60)),
{
    values.0 == 7 && values.1 == 9 && values.2 == 40 && values.3 == 60
}

pub fn rollback_keeps_first_error_and_original_evidence() {
    proof {
        assert(unlaunched.ensures(((7u8, 9u8),), Ok(true)));
        assert(unlaunched.ensures(((7u8, 8u8),), Err(53u8)));
        assert(decode_rollback_dispatch.ensures((30u8,), Ok(40u8)));
        assert(decode_rollback_dispatch.ensures((31u8,), Err(14u8)));
        assert(decode_rollback_permit.ensures((50u8,), Ok(60u8)));
        assert(decode_rollback_permit.ensures((51u8,), Err(29u8)));
        assert(accepted_rollback.ensures(((7u8, 9u8, 40u8, 60u8),), true));
        assert(one_provider_answer(unlaunched, (7u8, 9u8)));
        assert(one_provider_answer(unlaunched, (7u8, 8u8)));
        assert(one_provider_answer(decode_rollback_dispatch, 30u8));
        assert(one_provider_answer(decode_rollback_dispatch, 31u8));
        assert(one_provider_answer(decode_rollback_permit, 50u8));
        assert(one_provider_answer(decode_rollback_permit, 51u8));
        assert(one_provider_answer(accepted_rollback, (7u8, 9u8, 40u8, 60u8)));
    }
    use LossRollbackEvidence::*;
    let incomplete = qualify_settled_loss_rollback(Incomplete, unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let untouched = qualify_settled_loss_rollback(Unlaunched { source: 7, home: 9 }, unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let bad_text = qualify_settled_loss_rollback(Unlaunched { source: 7, home: 8 }, unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let bad_dispatch = qualify_settled_loss_rollback(Dispatched { source: 7, home: 9, dispatch: 31, permit: 51 },
        unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let bad_permit = qualify_settled_loss_rollback(Dispatched { source: 7, home: 9, dispatch: 30, permit: 51 },
        unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    let accepted = qualify_settled_loss_rollback(Dispatched { source: 7, home: 9, dispatch: 30, permit: 50 },
        unlaunched, decode_rollback_dispatch, decode_rollback_permit, accepted_rollback);
    assert(incomplete == Ok(false) && untouched == Ok(true) && bad_text == Err(53u8) && bad_dispatch == Err(14u8) && bad_permit == Err(29u8) && accepted == Ok(true)); // checks settled_rollback_result with retained_provider_source_client::rollback_keeps_first_error_and_original_evidence in retained_provider_readback::settled_loss_rollback_decodes_dispatch_before_permit
}

proof fn pause_provider_source_has_one_answer<'a, Runtime, Home, ValidationError, Error, Read, Validate, Observe>(
    runtime: Option<Runtime>, requested: &PauseReplayTarget<'a>, conflict: &Error,
    read_home: Read, validate: Validate, observe: Observe,
    one: &Result<Runtime, Error>, other: &Result<Runtime, Error>,
)
    where Read: FnOnce(()) -> Option<Home>,
          Validate: FnOnce(Home) -> Result<(), ValidationError>,
          Observe: FnOnce((Runtime, Home)) -> RetainedPauseSource<'a>,
    requires
        pause_source_questions(runtime, read_home, validate, observe),
        pause_provider_source_result(runtime, requested, conflict, read_home, validate, observe, one),
        pause_provider_source_result(runtime, requested, conflict, read_home, validate, observe, other),
    ensures *one == *other,
{
}

proof fn revive_provider_source_has_one_answer<
    'a, Runtime, Recovery, Home, ValidationError, QuiescenceError, Error,
    RecoveryRead, HomeRead, Controller, Claim, Observe, Validate, Stop,
>(
    source: &Result<Runtime, Error>, requested: &ReviveAllocation<'a>, conflict: &Error,
    read_recovery: RecoveryRead, read_home: HomeRead, read_controller: Controller,
    read_claim: Claim, observe: Observe, validate: Validate, quiescence: Stop,
    one: &Result<(), Error>, other: &Result<(), Error>,
)
    where RecoveryRead: FnOnce(()) -> Option<Recovery>,
          HomeRead: FnOnce(()) -> Option<Home>,
          Controller: FnOnce(Home) -> Option<&'a str>,
          Claim: FnOnce(Home) -> Option<ProviderClaimVersion<'a>>,
          Observe: FnOnce((Runtime, Recovery, &'a str, ProviderClaimVersion<'a>)) -> RetainedReviveSource<'a>,
          Validate: FnOnce(Recovery) -> Result<(), ValidationError>,
          Stop: FnOnce(()) -> Result<(), QuiescenceError>,
    requires
        revive_source_questions(source, requested, read_recovery, read_home, read_controller,
            read_claim, observe, validate, quiescence),
        revive_provider_source_result(source, requested, conflict, read_recovery, read_home,
            read_controller, read_claim, observe, validate, quiescence, one),
        revive_provider_source_result(source, requested, conflict, read_recovery, read_home,
            read_controller, read_claim, observe, validate, quiescence, other),
    ensures *one == *other,
{
}

proof fn settled_rollback_has_one_answer<Source, Home, Dispatch, Permit, D, P, Error, Read, DecodeD, DecodeP, Compare>(
    evidence: LossRollbackEvidence<Source, Home, Dispatch, Permit>, unlaunched: Read,
    decode_dispatch: DecodeD, decode_permit: DecodeP, compare: Compare,
    one: &Result<bool, Error>, other: &Result<bool, Error>,
)
    where Read: FnOnce((Source, Home)) -> Result<bool, Error>,
          DecodeD: FnOnce(Dispatch) -> Result<D, Error>,
          DecodeP: FnOnce(Permit) -> Result<P, Error>,
          Compare: FnOnce((Source, Home, D, P)) -> bool,
    requires
        settled_rollback_questions(evidence, unlaunched, decode_dispatch, decode_permit, compare),
        settled_rollback_result(evidence, unlaunched, decode_dispatch, decode_permit, compare, one),
        settled_rollback_result(evidence, unlaunched, decode_dispatch, decode_permit, compare, other),
    ensures *one == *other,
{
}

}
