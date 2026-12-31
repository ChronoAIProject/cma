use cma_platform::managed_prompt::{guidance_end, managed_guidance_prefix, managed_prompt_owner_start};
use vstd::prelude::*;

verus! {

pub fn check_managed_guidance_prefix(prompt: &[u8], prefix: &[u8]) {
    let sample: &[u8] = &[b'g', b'\n', b'\n', b'x'];
    let initial: &[u8] = &[b'g'];
    assert(sample@ =~= seq![b'g', b'\n', b'\n', b'x']);
    assert(initial@ =~= seq![b'g']);
    assert(guidance_end(sample@, initial@, 3));
    let exact = managed_guidance_prefix(sample, initial);
    assert(exact == Some(3usize)); // checks managed_guidance_prefix_rule with managed_prompt_client::check_managed_guidance_prefix in managed_prompt_boundary::managed_prompt_preserves_the_exact_owner_text
    let single_break = managed_guidance_prefix(&[b'g', b'\n', b'x'], &[b'g']);
    assert(single_break is None);
    let result = managed_guidance_prefix(prompt, prefix);
    if let Some(end) = result {
        assert(end as int <= prompt@.len());
        assert(prefix@.len() == prompt@.len() || end as int == prefix@.len() + 2);
    }
}

pub fn check_managed_prompt_owner_start(prompt: &[u8], guidance: &[u8], prior: &[String]) {
    let sample: &[u8] = &[b'g', b'\n', b'\n', b'x'];
    let initial: &[u8] = &[b'g'];
    let absent: &[String] = &[];
    assert(sample@ =~= seq![b'g', b'\n', b'\n', b'x']);
    assert(initial@ =~= seq![b'g']);
    assert(absent@.len() == 0);
    assert(guidance_end(sample@, initial@, 3));
    let known = managed_prompt_owner_start(sample, initial, absent);
    assert(known == 3); // checks managed_prompt_owner_start_rule with managed_prompt_client::check_managed_prompt_owner_start in managed_prompt_boundary::managed_prompt_preserves_the_exact_owner_text
    let unmatched = managed_prompt_owner_start(&[b'g', b'\n', b'x'], &[b'g'], &[]);
    assert(unmatched == 0);
    let end = managed_prompt_owner_start(prompt, guidance, prior);
    assert(end as int <= prompt@.len());
}

}
