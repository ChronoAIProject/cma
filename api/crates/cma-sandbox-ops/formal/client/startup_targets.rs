use cma_sandbox_ops::reconciliation_startup_targets::rules::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_startup_target_alias_valid_rule() {
    proof {
        reveal_strlit("m");
        reveal_strlit("");
        reveal_strlit("a\u{80}b");
        vstd::string::is_ascii_spec_bytes("m");
        vstd::string::is_ascii_spec_bytes("");
        assert("a\u{80}b"@[1] == '\u{80}');
        assert("m"@ =~= seq!['m']);
        assert("m".spec_bytes().len() == 1);
    }
    let valid = startup_target_alias_valid("m");
    assert(valid);
    let control = startup_target_alias_valid("a\u{80}b");
    assert(!control);
    let empty = startup_target_alias_valid("");
    assert(!empty); // checks startup_target_alias_valid_rule with check_startup_target_alias_valid_rule in startup_targets::claims_require_every_exact_alias
}

pub fn check_startup_target_claim_aliases_rule() {
    proof {
        reveal_strlit("c");
        reveal_strlit("u");
        reveal_strlit("m");
        vstd::string::is_ascii_spec_bytes("c");
        vstd::string::is_ascii_spec_bytes("u");
        vstd::string::is_ascii_spec_bytes("m");
        assert("c"@ =~= seq!['c']);
        assert("c".spec_bytes().len() == 1);
        assert("u"@ =~= seq!['u']);
        assert("u".spec_bytes().len() == 1);
        assert("m"@ =~= seq!['m']);
        assert("m".spec_bytes().len() == 1);
    }
    let exact = startup_target_claim_aliases("c", "u", Some("m")).unwrap();
    assert(exact@[2].kind == StartupAliasKind::NativeMember); // checks startup_target_claim_aliases_rule with check_startup_target_claim_aliases_rule in startup_targets::claims_require_every_exact_alias
    assert(exact@[0].value@ == "c"@ && exact@[1].value@ == "u"@ && exact@[2].value@ == "m"@);
    let incomplete = startup_target_claim_aliases("c", "u", None);
    assert(incomplete.is_none());
}

pub fn check_startup_target_alias_conflict_rule() {
    let runtime = StartupTargetAlias { kind: StartupAliasKind::Runtime, value: "same" };
    let home = StartupTargetAlias { kind: StartupAliasKind::HomeVolume, value: "same" };
    let aliases = &[runtime];
    assert(aliases@[0].kind == StartupAliasKind::Runtime);
    let separate = startup_target_alias_conflict(aliases, home);
    assert(!separate); // checks startup_target_alias_conflict_rule with check_startup_target_alias_conflict_rule in startup_targets::startup_overlap_uses_all_actual_binding_aliases
    let exact = startup_target_alias_conflict(aliases, runtime);
    assert(exact);
}

pub fn check_startup_targets_disjoint_rule() {
    let alias = StartupTargetAlias { kind: StartupAliasKind::Runtime, value: "same" };
    let current = &[alias, alias];
    assert(current@[0] == alias && current@[1] == alias);
    let local_repetition = startup_targets_disjoint(&[], current);
    assert(local_repetition);
    let prior = &[alias];
    assert(prior@[0] == alias);
    let conflict = startup_targets_disjoint(prior, current);
    assert(!conflict); // checks startup_targets_disjoint_rule with check_startup_targets_disjoint_rule in startup_targets::startup_overlap_uses_all_actual_binding_aliases
}

pub fn check_startup_target_runtime_rule() {
    proof {
        reveal_strlit("h");
        reveal_strlit("m");
        reveal_strlit("u");
        vstd::string::is_ascii_spec_bytes("h");
        vstd::string::is_ascii_spec_bytes("m");
        vstd::string::is_ascii_spec_bytes("u");
        assert("h"@ =~= seq!['h']);
        assert("h".spec_bytes().len() == 1);
        assert("m"@ =~= seq!['m']);
        assert("m".spec_bytes().len() == 1);
        assert("u"@ =~= seq!['u']);
        assert("u".spec_bytes().len() == 1);
    }
    let exact = startup_target_runtime(Some(StartupRuntime { handle: "h", member: Ok(Some(("m", "u"))) })).unwrap();
    assert(exact@[0].unwrap().value@ == "h"@ && exact@[1].unwrap().value@ == "m"@);
    assert(exact@[2].unwrap().kind == StartupAliasKind::NativeMemberUid); // checks startup_target_runtime_rule with check_startup_target_runtime_rule in startup_targets::startup_overlap_uses_all_actual_binding_aliases
    let invalid = startup_target_runtime(Some(StartupRuntime { handle: "h", member: Err(AmbiguousStartupTarget) }));
    assert(invalid is Err);
}

pub fn check_startup_target_home_rule() {
    let no_home = startup_target_home(None, None, None);
    assert(no_home is Ok);
    let native = Some(StartupRuntime { handle: "h", member: Ok(Some(("m", "u"))) });
    let refused = startup_target_home(None, native, None);
    assert(refused is Err);
    let claim = StartupClaim { name: "c", uid: "u", member: Some("m") };
    let home = StartupHome {
        volume: "volume",
        receipt: Some(StartupHomeReceipt { storage: "storage", generation: "pvc", native: None }),
        pool: Some(StartupPool { cleanup: true, assigned: Some(claim) }),
    };
    let cleaning = startup_target_home(None, native, Some(home));
    assert(cleaning is Err); // checks startup_target_home_rule with check_startup_target_home_rule in startup_targets::startup_overlap_uses_all_actual_binding_aliases
}
}
