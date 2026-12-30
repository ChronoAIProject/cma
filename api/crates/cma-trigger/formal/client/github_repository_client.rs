use cma_trigger::nyxid::github::repository_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_github_recorded_scope() {
    let foreign = github_recorded_scope_allowed(true,false,true);
    assert(!foreign); // checks github_recorded_scope_result with check_github_recorded_scope in github_live_scope_refuses_mismatch_before_repository_reads
    let exact = github_recorded_scope_allowed(true,true,true);
    assert(exact);
}

pub fn check_github_scope_agreement() {
    let mismatch = github_scope_agreement(true,false);
    assert(mismatch is None); // checks github_scope_agreement_result with check_github_scope_agreement in github_live_scope_refuses_mismatch_before_repository_reads
    let accepted = github_scope_agreement(true,true);
    assert(accepted == Some(true));
    let insufficient = github_scope_agreement(false,false);
    assert(insufficient == Some(false));
}

pub fn check_github_repository_usable() {
    let private_write = github_repository_usable(true,true,false,true,false,true);
    assert(!private_write); // checks github_repository_result with check_github_repository_usable in github_repository_reference_and_commit_keep_exact_bounds
    let private_read = github_repository_usable(false,true,false,true,true,false);
    assert(private_read);
    let active_write = github_repository_usable(true,true,false,false,false,true);
    assert(active_write);
    let disabled = github_repository_usable(false,true,true,false,false,true);
    assert(!disabled);
}

pub fn check_github_reference(pin: &str, reference: &str, default: &str)
    requires 0 < pin.spec_bytes().len() <= 255
{
    let selected = github_reference(Some(pin),Some(reference),default);
    assert(selected == Some(pin)); // checks github_reference_result with check_github_reference in github_repository_reference_and_commit_keep_exact_bounds
    proof { reveal_strlit(""); }
    assert(""@ =~= Seq::<char>::empty());
    assert(encode_utf8(Seq::<char>::empty()).len() == 0) by(compute);
    assert("".spec_bytes().len() == 0);
    let refused = github_reference(Some(""),Some("fallback"),"main");
    assert(refused is None);
    proof { reveal_strlit("m"); }
    assert("m"@ =~= seq!['m']);
    assert(encode_utf8(seq!['m']).len() == 1) by(compute);
    assert("m".spec_bytes().len() == 1);
    let fallback = github_reference(None,None,"m");
    assert(fallback == Some("m"));
}

pub fn check_github_commit_evidence() {
    let prefix = [b'a';39];
    assert(forall|i:int| 0 <= i < prefix@.len() ==> #[trigger] prefix@[i] == b'a');
    let mut wrong: Vec<u8> = Vec::new();
    wrong.extend_from_slice(&prefix);
    wrong.push(b'g');
    assert(wrong@.len() == 40 && wrong@[39] == b'g');
    assert(!github_commit_hex(wrong@[39]));
    let rejected = github_commit_evidence_valid(&wrong,None);
    assert(!rejected); // checks github_commit_result with check_github_commit_evidence in github_repository_reference_and_commit_keep_exact_bounds
    let valid = [b'A';40];
    assert(forall|i:int| 0 <= i < valid@.len() ==> #[trigger] valid@[i] == b'A');
    let accepted = github_commit_evidence_valid(&valid,None);
    assert(accepted);
    let wrong_pin = [b'b';40];
    assert(wrong_pin@[0] == b'b' && valid@[0] == b'A');
    let mismatch = github_commit_evidence_valid(&valid,Some(&wrong_pin));
    assert(!mismatch);
    let pin = [b'a';40];
    assert(forall|i:int| 0 <= i < pin@.len() ==> #[trigger] pin@[i] == b'a');
    let valid_bytes: &[u8] = &valid;
    let pin_bytes: &[u8] = &pin;
    assert(valid_bytes@.len() == 40 && pin_bytes@.len() == 40);
    assert forall|i:int| 0 <= i < valid_bytes@.len() implies
        github_commit_pin_byte(Some(pin_bytes), i, #[trigger] valid_bytes@[i]) by {
            assert(valid_bytes@[i] == b'A' && pin_bytes@[i] == b'a');
        }
    let same_object = github_commit_evidence_valid(&valid,Some(&pin));
    assert(same_object);
}
}
