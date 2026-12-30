use cma_runtime_wire::{
    owner_protocol::{valid_sandbox_owner_token, SandboxOwnerToken},
    has_non_whitespace, valid_owner_text,
};

verus! {

pub fn check_nonblank_text(value: &str) {
    proof {
        reveal_strlit("");
        reveal_strlit("m");
        assert(!"m"@[0].is_whitespace());
    }
    let blank = has_non_whitespace("");
    assert(!blank); // checks nonblank_text_rule with check_nonblank_text in sandbox_owner::nonblank_text_uses_unicode_whitespace
    let nonblank = has_non_whitespace("m");
    assert(nonblank);
    let result = has_non_whitespace(value);
    let ghost text = value@;
    assert(!result <==> forall |i: int| 0 <= i < text.len() ==> (#[trigger] text[i]).is_whitespace());
}

pub fn check_owner_text(value: &str, maximum: usize) {
    proof {
        reveal_strlit(" ");
        reveal_strlit("m");
        assert("m"@ =~= seq!['m']);
        assert(vstd::utf8::encode_utf8(seq!['m']).len() == 1) by (compute);
        assert(!"m"@[0].is_whitespace());
    }
    let blank = valid_owner_text(" ", 10);
    assert(!blank); // checks owner_text_rule with check_owner_text in sandbox_owner::owner_text_preserves_padding_counts_bytes_and_refuses_controls
    let member = valid_owner_text("m", 1);
    assert(member);
    let accepted = valid_owner_text(value, maximum);
    assert(accepted ==> value.spec_bytes().len() <= maximum);
    assert(accepted ==> exists |i: int| 0 <= i < value@.len() && !(#[trigger] value@[i]).is_whitespace());
    assert(accepted ==> forall |i: int| 0 <= i < value@.len()
        ==> { let code = (#[trigger] value@[i]) as u32; 32 <= code < 127 || code >= 160 });
}

proof fn repeated_home_ascii_bytes(length: nat)
    ensures vstd::utf8::encode_utf8(Seq::new(length, |_: int| 'a')) =~= Seq::new(length, |_: int| b'a'),
    decreases length,
{
    let text = Seq::new(length, |_: int| 'a');
    if length > 0 {
        let prefix = Seq::new((length - 1) as nat, |_: int| 'a');
        repeated_home_ascii_bytes((length - 1) as nat);
        assert(text =~= prefix.push('a'));
        vstd::utf8::encode_utf8_push(prefix, 'a');
        let byte = vstd::utf8::encode_utf8(seq!['a']);
        assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
        assert('a' as u32 == 97);
        assert((97u32 & 127) as u8 == b'a') by (bit_vector);
        assert(vstd::utf8::encode_utf8(seq!['a'])[0] == b'a') by (compute);
        assert(byte =~= seq![b'a']);
    } else {
        assert(text =~= seq![]);
    }
}

pub fn check_sandbox_owner_token(token: SandboxOwnerToken<'_>) {
    let home = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    proof {
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        reveal_strlit("m");
        reveal_strlit("s");
        reveal_strlit("b");
        assert("m"@ =~= seq!['m']);
        assert("s"@ =~= seq!['s']);
        assert("b"@ =~= seq!['b']);
        assert(vstd::utf8::encode_utf8(seq!['m']).len() == 1) by (compute);
        assert(vstd::utf8::encode_utf8(seq!['s']).len() == 1) by (compute);
        assert(vstd::utf8::encode_utf8(seq!['b']).len() == 1) by (compute);
        assert(!"m"@[0].is_whitespace());
        assert(!"s"@[0].is_whitespace());
        assert(!"b"@[0].is_whitespace());
        assert(home@ =~= Seq::new(43, |_: int| 'a'));
        repeated_home_ascii_bytes(43);
        assert(home.spec_bytes() =~= Seq::new(43, |_: int| b'a'));
    }
    let current = SandboxOwnerToken {
        protocol: 1, member: "m", epoch: 3, sandbox: "s", generation: 2, boot: "b", home,
    };
    let wrong_version = valid_sandbox_owner_token(SandboxOwnerToken { protocol: 2, ..current });
    assert(!wrong_version); // checks sandbox_owner_token_result with check_sandbox_owner_token in sandbox_owner::sandbox_owner_requires_the_current_wire_version_and_each_token_field
    let admitted = valid_sandbox_owner_token(current);
    assert(admitted);

    let accepted = valid_sandbox_owner_token(token);
    assert(accepted ==> token.protocol == 1 && token.epoch > 0 && token.generation > 0);
    assert(accepted ==> token.home.spec_bytes().len() == 43
        && token.member.spec_bytes().len() <= 128 && token.boot.spec_bytes().len() <= 128
        && token.sandbox.spec_bytes().len() <= 256);
}

}
