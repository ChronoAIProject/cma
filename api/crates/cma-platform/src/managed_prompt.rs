//! Recover the owner's text from a retained managed prompt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("managed_prompt_spec.rs");

// Rule — Consume a complete guidance match or the matching prefix plus both newline bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_guidance_prefix_rule(prompt, prefix, result)))]
pub fn managed_guidance_prefix(prompt: &[u8], prefix: &[u8]) -> Option<usize> {
    if prefix.len() > prompt.len() {
        return None;
    }
    let start = if prefix.len() == prompt.len() {
        prefix.len()
    } else {
        if prompt.len() - prefix.len() < 2
            || prompt[prefix.len()] != b'\n'
            || prompt[prefix.len() + 1] != b'\n'
        {
            return None;
        }
        prefix.len() + 2
    };

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(),
            prefix.len() <= prompt.len(),
            delimiter_end(prompt@, prefix@.len() as int, start as int),
            forall|i: int| 0 <= i < index ==> #[trigger] prefix@[i] == prompt@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if prompt[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(prefix@[index as int] != prompt@[index as int]);
                assert(!matching_prefix(prompt@, prefix@));
            }
            return None;
        }
        index += 1;
    }
    Some(start)
}

// Rule — Remove the greatest eligible prefix from the current or retained guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_prompt_owner_start_rule(prompt, guidance, retained, result)))]
pub fn managed_prompt_owner_start(prompt: &[u8], guidance: &[u8], retained: &[String]) -> usize {
    let mut best = managed_guidance_prefix(prompt, guidance).unwrap_or(0);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= retained.len(),
            best <= prompt.len(),
            forall|end: int| #[trigger] guidance_end(prompt@, guidance@, end)
                ==> end <= best,
            forall|i: int, end: int| 0 <= i < index
                && #[trigger] retained_guidance_end(prompt@, retained, i, end) ==> end <= best,
            best == 0 || guidance_end(prompt@, guidance@, best as int)
                || exists|i: int| 0 <= i < index
                    && #[trigger] retained_guidance_end(prompt@, retained, i, best as int),
        decreases retained.len() - index,
    ))]
    while index < retained.len() {
        let prefix = retained[index].as_str().as_bytes();
        if let Some(candidate) = managed_guidance_prefix(prompt, prefix) {
            if candidate > best {
                best = candidate;
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(retained_guidance_end(prompt@, retained, index as int, best as int));
                }
            }
        }
        index += 1;
    }
    best
}

// Rule — Use exactly two line feeds before nonempty owner text, and no separator for an empty suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_prompt_separator_rule(owner, result)))]
pub fn managed_prompt_separator(owner: &str) -> &'static str {
    if owner.is_empty() {
        ""
    } else {
        "\n\n"
    }
}
