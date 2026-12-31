use cma_sandbox_adapter::{codex_history_policy::*, codex_recovery_policy::*};
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{is_ascii_chars, is_ascii_chars_encode_utf8};

verus! {

pub fn check_codex_recovery_boot(boot: &[u8]) {
    let granted = codex_recovery_boot(boot);
    let ghost malformed = boot@.len() != 32
        || exists |i: int| 0 <= i < boot@.len()
            && !(48 <= #[trigger] boot@[i] <= 57 || 97 <= boot@[i] <= 102);
    assert(!granted == malformed); // checks codex_recovery_boot_rule with check_codex_recovery_boot in codex_recovery_policy_boundaries
    let allowed = [b'a'; 32];
    let mut wrong_case = allowed;
    wrong_case[0] = b'A';
    let accepted = codex_recovery_boot(&allowed);
    let refused = codex_recovery_boot(&wrong_case);
    proof {
        assert(allowed@ =~= Seq::new(32, |_: int| b'a'));
        assert(forall |i: int| 0 <= i < allowed@.len()
            ==> recovery_hex_byte(#[trigger] allowed@[i]));
        assert(!recovery_hex_byte(wrong_case@[0]));
        assert(exists |i: int| 0 <= i < wrong_case@.len()
            && !recovery_hex_byte(#[trigger] wrong_case@[i]));
    }
    assert(accepted && !refused);
}

pub fn check_codex_recovery_agent(agent: &[u8]) {
    let granted = codex_recovery_agent(agent);
    let ghost malformed = agent@.len() != 36
        || agent@[0] != 97 || agent@[1] != 103 || agent@[2] != 116 || agent@[3] != 95
        || exists |i: int| 4 <= i < agent@.len()
            && !(48 <= #[trigger] agent@[i] <= 57 || 97 <= agent@[i] <= 102);
    assert(!granted == malformed); // checks codex_recovery_agent_rule with check_codex_recovery_agent in codex_recovery_policy_boundaries
    let mut agent = [b'a'; 36];
    agent[1] = b'g';
    agent[2] = b't';
    agent[3] = b'_';
    let accepted = codex_recovery_agent(&agent);
    proof {
        assert forall |i: int| 4 <= i < agent@.len()
            implies recovery_hex_byte(#[trigger] agent@[i]) by {
                assert(agent@[i] == b'a');
            };
    }
    agent[1] = b'x';
    let refused = codex_recovery_agent(&agent);
    assert(accepted && !refused);
}

pub fn check_codex_recovery_cardinality(available: usize) {
    let granted = codex_recovery_cardinality(available);
    let last = codex_recovery_cardinality(16);
    let refused = codex_recovery_cardinality(17);
    assert((granted ==> available < 17) && last && !refused); // checks codex_recovery_cardinality_rule with check_codex_recovery_cardinality in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_ledger_count(journals: u64, authorities: u64) {
    let granted = codex_recovery_ledger_count(journals, authorities);
    let last = codex_recovery_ledger_count(1, 127);
    let refused = codex_recovery_ledger_count(1, 128);
    assert((!granted == (journals as int + authorities as int > 128)) && last && !refused); // checks codex_recovery_ledger_count_rule with check_codex_recovery_ledger_count in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_plan_size(bytes: usize) {
    let granted = codex_recovery_plan_size(bytes);
    let last = codex_recovery_plan_size(65536);
    let refused = codex_recovery_plan_size(65537);
    assert((granted ==> bytes < 65537) && last && !refused); // checks codex_recovery_plan_size_rule with check_codex_recovery_plan_size in codex_recovery_policy_boundaries
}


pub fn check_codex_recovery_reason(code: &str) {
    let reason = codex_recovery_reason(code);
    let missing = codex_recovery_reason("history_missing");
    let unknown = codex_recovery_reason("different");
    proof {
        reveal_strlit("different");
        reveal_strlit("history_missing");
        assert("different"@.len() == 9 && "history_missing"@.len() == 15);
        assert("different"@ != "deadline"@);
        assert("different"@ != "boot_changed"@);
        assert("different"@ != "home_changed"@);
        assert("different"@ != "ledger_changed"@);
    }
    let ghost expected_temporary = code@ == "deadline"@ || code@ == "evidence_unavailable"@;
    let ghost exact = ((reason is Deadline || reason is Unavailable) == expected_temporary)
        && ((reason is MissingHistory) == (code@ == "history_missing"@));
    assert(exact && missing is MissingHistory && unknown is Ineligible); // checks codex_recovery_reason_rule with check_codex_recovery_reason in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_reply(
    version: Option<i64>, status: Option<&str>, code: Option<&str>, action: Option<&str>,
) {
    let reply = codex_recovery_reply(version, status, code, action);
    let ghost refused = match status { Some(s) => s@ == "refused"@, None => false };
    let ghost inspecting = match action { Some(a) => a@ == "inspect"@, None => false };
    let ghost temporary = match code {
        Some(c) => c@ == "deadline"@ || c@ == "evidence_unavailable"@,
        None => false,
    };
    let ghost exact = ((reply is Malformed) == (version != Some(1)))
        && ((reply is Pass) == (version == Some(1) && !refused))
        && ((reply is Retry) == (version == Some(1) && refused && inspecting && temporary))
        && ((reply is Refused) == (version == Some(1) && refused && !(inspecting && temporary)));
    assert(exact); // checks codex_recovery_reply_rule with check_codex_recovery_reply in codex_recovery_policy_boundaries

    let inspect = codex_recovery_reply(Some(1), Some("refused"), Some("deadline"), Some("inspect"));
    let idle = codex_recovery_reply(Some(1), Some("refused"), Some("deadline"), Some("inspect_idle"));
    let version_changed = codex_recovery_reply(Some(2), Some("refused"), Some("deadline"), Some("inspect"));
    proof {
        reveal_strlit("inspect");
        reveal_strlit("inspect_idle");
        assert("inspect"@.len() == 7 && "inspect_idle"@.len() == 12);
    }
    assert(inspect is Retry && idle is Refused && version_changed is Malformed);
}

pub fn check_codex_recovery_boot_status(requested: &str, observed: &str, pending: bool) {
    let actual = codex_recovery_boot_status(requested, observed, pending);
    let same = codex_recovery_boot_status("boot", "boot", false);
    let mismatched = codex_recovery_boot_status("boot", "", true);
    proof {
        reveal_strlit("boot");
        reveal_strlit("");
        assert("boot"@.len() == 4 && ""@.len() == 0);
    }
    let ghost exact = ((actual is ChangedBoot) == (requested@ != observed@))
        && ((actual is Ready) == (requested@ == observed@ && !pending))
        && ((actual is RestorePending) == (requested@ == observed@ && pending));
    assert(exact && same is Ready && mismatched is ChangedBoot); // checks codex_recovery_boot_status_rule with check_codex_recovery_boot_status in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_nonexecuting_identity(
    admitted: CodexNonexecutingIdentity<'_>, fresh: CodexNonexecutingIdentity<'_>,
) {
    let ghost changed = admitted.version != fresh.version || admitted.runtime@ != fresh.runtime@
        || admitted.request_digest@ != fresh.request_digest@ || admitted.home@ != fresh.home@;
    let valid = codex_recovery_nonexecuting_identity(admitted, fresh);
    assert(!valid == changed); // checks codex_recovery_nonexecuting_identity_rule with check_codex_recovery_nonexecuting_identity in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_quiesced(status: Option<&str>, expected: &str, observed: Option<&str>) {
    let actual = codex_recovery_quiesced(status, expected, observed);
    let ghost status_ok = match status { Some(text) => text@ == "quiesced"@, None => false };
    let ghost digest_ok = match observed { Some(text) => text@ == expected@, None => false };
    let exact = codex_recovery_quiesced(Some("quiesced"), "digest", Some("digest"));
    let missing = codex_recovery_quiesced(Some("quiesced"), "digest", None);
    assert((actual == (status_ok && digest_ok)) && exact && !missing); // checks codex_recovery_quiesced_rule with check_codex_recovery_quiesced in codex_recovery_policy_boundaries
}


pub fn check_codex_recovery_quiesce_id(operation: &str) {
    let accepted = codex_recovery_quiesce_id(operation);
    let ghost bad = operation.spec_bytes().len() == 0 || operation.spec_bytes().len() > 256
        || (exists |i: int| 0 <= i < operation@.len() && {
            let value = (#[trigger] operation@[i]) as u32;
            value < 32 || 127 <= value < 160
        });
    assert(!accepted == bad); // checks codex_recovery_quiesce_id_rule with check_codex_recovery_quiesce_id in codex_recovery_policy_boundaries

    let kept = codex_recovery_quiesce_id(" ");
    let refused = codex_recovery_quiesce_id("");
    proof {
        reveal_strlit(" ");
        reveal_strlit("");
        assert(" "@ =~= seq![' ']);
        assert(""@ =~= Seq::<char>::empty());
        assert(is_ascii_chars(" "@) && is_ascii_chars(""@));
        is_ascii_chars_encode_utf8(" "@);
        is_ascii_chars_encode_utf8(""@);
        assert(" ".spec_bytes() =~= seq![32u8]);
        assert("".spec_bytes() =~= Seq::<u8>::empty());
    }
    assert(kept && !refused);
}

pub fn check_codex_recovery_inspection_shape(
    status: Option<&str>, runtime_same: bool, agents_same: bool, action: Option<&str>,
) {
    let result = codex_recovery_inspection_shape(status, runtime_same, agents_same, action);
    let ghost inspected = match status { Some(value) => value@ == "inspected"@, None => false };
    let ghost idle = match action { Some(value) => value@ == "inspect_idle"@, None => false };
    let ghost correct = match result {
        Some(actual) => inspected && runtime_same && agents_same && actual == idle,
        None => !inspected || !runtime_same || !agents_same,
    };
    let good = codex_recovery_inspection_shape(Some("inspected"), true, true, Some("inspect_idle"));
    let changed = codex_recovery_inspection_shape(Some("inspected"), true, false, Some("inspect_idle"));
    assert(correct && good == Some(true) && changed is None); // checks codex_recovery_inspection_shape_rule with check_codex_recovery_inspection_shape in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_plan_shape(fields: Option<usize>, bytes: usize) {
    let granted = codex_recovery_plan_shape(fields, bytes);
    let ghost populated = match fields { Some(count) => count > 0, None => false };
    let last = codex_recovery_plan_shape(Some(1), 65536);
    let empty = codex_recovery_plan_shape(Some(0), 65536);
    assert((granted == (populated && bytes <= 65536)) && last && !empty); // checks codex_recovery_plan_shape_rule with check_codex_recovery_plan_shape in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_agent_unseen(previous: &[&str], candidate: &str) {
    let granted = codex_recovery_agent_unseen(previous, candidate);
    let ghost repeated = exists |i: int| 0 <= i < previous@.len() && (#[trigger] previous@[i])@ == candidate@;
    let early = codex_recovery_agent_unseen(&["first"], "");
    let late = codex_recovery_agent_unseen(&["other", "first"], "first");
    proof {
        reveal_strlit("first");
        reveal_strlit("");
        assert("first"@.len() != ""@.len());
    }
    assert(!granted == repeated && early && !late); // checks codex_recovery_agent_unseen_rule with check_codex_recovery_agent_unseen in codex_recovery_policy_boundaries
}

pub fn check_codex_recovery_idle_shape(ready: Option<bool>, format: Option<&str>) {
    let granted = codex_recovery_idle_shape(ready, format);
    let ghost required_format = match format {
        Some(value) => value@ == "legacy_v1_unused_process_scope"@,
        None => false,
    };
    let exact = codex_recovery_idle_shape(Some(true), Some("legacy_v1_unused_process_scope"));
    let missing = codex_recovery_idle_shape(None, Some("legacy_v1_unused_process_scope"));
    assert((granted == (ready == Some(true) && required_format)) && exact && !missing); // checks codex_recovery_idle_shape_rule with check_codex_recovery_idle_shape in codex_recovery_policy_boundaries
}

pub fn check_codex_history_membership(expected: &[CodexHistoryKey<'_>], key: CodexHistoryKey<'_>) {
    let found = codex_history_membership(expected, key);
    let ghost occurrence = exists |i: int| 0 <= i < expected@.len()
        && (#[trigger] expected@[i]).agent@ == key.agent@
        && expected@[i].conversation@ == key.conversation@;
    let rows = [CodexHistoryKey { agent: "agent", conversation: "first" }];
    let exact = codex_history_membership(&rows, CodexHistoryKey {
        agent: "agent", conversation: "first",
    });
    let other = codex_history_membership(&rows, CodexHistoryKey {
        agent: "agent", conversation: "",
    });
    proof {
        reveal_strlit("first");
        reveal_strlit("");
        assert("first"@.len() != ""@.len());
    }
    assert(found == occurrence && exact && !other); // checks codex_history_membership_rule with check_codex_history_membership in codex_recovery_policy_boundaries
}

pub fn check_codex_history_readback_prefix(
    entries: &[CodexHistoryRow<'_>], key: CodexHistoryKey<'_>, limit: usize,
) {
    let found = codex_history_readback_prefix(entries, key, limit);
    let ghost occurrence = limit <= entries@.len() && (exists |i: int| 0 <= i < limit
        && (#[trigger] entries@[i]).key.agent@ == key.agent@
        && entries@[i].key.conversation@ == key.conversation@);
    let rows = [CodexHistoryRow { key: CodexHistoryKey {
        agent: "agent", conversation: "first",
    }, digest: "" }];
    let exact = codex_history_readback_prefix(&rows, CodexHistoryKey {
        agent: "agent", conversation: "first",
    }, 1);
    let excludable = codex_history_readback_prefix(&rows, CodexHistoryKey {
        agent: "agent", conversation: "first",
    }, 0);
    assert(found == occurrence && exact && !excludable); // checks codex_history_readback_prefix_rule with check_codex_history_readback_prefix in codex_recovery_policy_boundaries
}

pub fn check_codex_history_bijection(
    expected: &[CodexHistoryKey<'_>],
    actual: &[CodexHistoryRow<'_>],
    wanted: usize,
    earlier: usize,
    compared: usize,
) {
    let admitted = codex_history_bijection(expected, actual);
    let ghost i = wanted as int;
    let ghost previous = earlier as int;
    let ghost j = compared as int;
    let ghost complete = i < expected@.len() ==> (
        exists |k: int| 0 <= k < actual@.len()
            && (#[trigger] actual@[k]).key.agent@ == expected@[i].agent@
            && actual@[k].key.conversation@ == expected@[i].conversation@
    );
    let ghost well_formed = j < actual@.len()
        ==> provider_finality_digest_rule(actual@[j].digest.spec_bytes());
    let ghost unique = previous < j < actual@.len() ==> (
        actual@[previous].key.agent@ != actual@[j].key.agent@
            || actual@[previous].key.conversation@ != actual@[j].key.conversation@
    );
    let no_agents = [];
    let no_histories = [];
    let empty = codex_history_bijection(&no_agents, &no_histories);
    let extra = [CodexHistoryRow {
        key: CodexHistoryKey { agent: "agent", conversation: "conversation" },
        digest: "",
    }];
    let refused = codex_history_bijection(&no_agents, &extra);
    assert(empty) by { // checks codex_history_bijection_rule with check_codex_history_bijection in codex_recovery_policy_boundaries
        assert(no_agents@.len() == 0 && no_histories@.len() == 0);
        assert(codex_history_readback_valid_prefix(no_agents@, no_histories@, 0));
    };
    assert((!admitted || (complete && well_formed && unique)) && !refused) by {
        if admitted {
            if i < expected@.len() {
                assert(codex_history_row_exists(actual@, expected@[i], actual@.len() as int));
                assert(exists |k: int| 0 <= k < actual@.len()
                    && (#[trigger] actual@[k]).key.agent@ == expected@[i].agent@
                    && actual@[k].key.conversation@ == expected@[i].conversation@);
            }
            if j < actual@.len() {
                assert(codex_history_readback_row(expected@, actual@, j));
                if previous < j && codex_history_key_eq(actual@[previous].key, actual@[j].key) {
                    assert(codex_history_row_exists(actual@, actual@[j].key, j));
                }
            }
        }
        assert(no_agents@.len() == 0 && no_histories@.len() == 0 && extra@.len() == 1);
        assert(!codex_history_key_exists(no_agents@, extra@[0].key));
        assert(!codex_history_readback_row(no_agents@, extra@, 0));
        assert(!codex_history_readback_valid_prefix(no_agents@, extra@, 1)) by {
            if codex_history_readback_valid_prefix(no_agents@, extra@, 1) {
                assert(codex_history_readback_row(no_agents@, extra@, 0));
            }
        };
        assert(codex_history_readback_valid_prefix(no_agents@, no_histories@, 0));
        assert(!refused);
    };
}


pub fn check_codex_history_count(expected: usize, returned: usize) {
    let within = codex_history_count(expected, returned);
    let equal = codex_history_count(16, 16);
    let extra = codex_history_count(16, 17);
    assert((within ==> returned <= expected) && equal && !extra); // checks codex_history_count_rule with check_codex_history_count in codex_recovery_policy_boundaries
}

}
