//! Definitions that move to `cma-pools`.

use super::*;

pub(crate) fn profile_with_instructions(
    mut profile: AgentLifecycleProfile,
    instructions: Option<&str>,
) -> AgentLifecycleProfile {
    if let Some(instructions) = instructions {
        profile.system_prompt = Some(match profile.system_prompt {
            Some(prompt) if !prompt.is_empty() => format!("{instructions}\n\n{prompt}"),
            _ => instructions.to_owned(),
        });
    }
    profile
}
