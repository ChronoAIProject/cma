pub enum Greeting<F> {
    Fresh(F),
    Existing,
}

// formal: blocked — Accept the native already-initialized signal only with the configured exact provider evidence. | Frame JSON | A missing field and a null field remain distinct. Every other reply passes to normal RPC decoding. | acp_evidence_tests::native_greeting_rejects_lookalikes
pub fn greeting<F: std::ops::Deref<Target = serde_json::Value>, E>(
    frame: F,
    expected: Option<&serde_json::Value>,
    decode: impl FnOnce(F) -> Result<F, E>,
) -> Result<Greeting<F>, E> {
    if expected.is_some_and(|e| frame.get("error") == Some(e)) {
        Ok(Greeting::Existing)
    } else {
        decode(frame).map(Greeting::Fresh)
    }
}

// formal: blocked — Check native tool eligibility at the exact greeting transition. | JSON capability, retained binding and owner callbacks | Fresh setup requires explicit HTTP; an existing setup requires an exact admitted session even with a durable receipt. | fresh_and_resumed_sessions_receive_only_explicit_negotiated_channel_tool
pub fn channel_tool<F: std::ops::Deref<Target = serde_json::Value>>(
    greeting: &Greeting<F>,
    resume: Option<&str>,
    completed: bool,
    reopening: bool,
    owned: impl Fn(&str) -> bool,
) -> Result<(), SetupFailure> {
    match greeting {
        Greeting::Fresh(hello)
            if hello.pointer("/agentCapabilities/mcpCapabilities/http")
                == Some(&serde_json::Value::Bool(true)) =>
        {
            Ok(())
        }
        Greeting::Existing if resume.is_some_and(|id| owned(id) || reopening || completed) => {
            Ok(())
        }
        Greeting::Existing => Err(SetupFailure::Unverified),
        Greeting::Fresh(_) => Err(SetupFailure::Unsupported(
            "runtime cannot establish the required channel reply tool connection",
        )),
    }
}

// formal: blocked — Check native tool eligibility at the exact greeting transition. | JSON capability, retained binding and owner callbacks | Fresh setup requires explicit HTTP; an existing setup requires an exact admitted session even with a durable receipt. | fresh_and_resumed_sessions_receive_only_explicit_negotiated_channel_tool
pub fn provider_tool<F: std::ops::Deref<Target = serde_json::Value>>(
    greeting: &Greeting<F>,
    resume: Option<&str>,
    completed: bool,
    reopening: bool,
    observed: impl Fn() -> bool,
    owned: impl Fn(&str) -> bool,
) -> Result<(), SetupFailure> {
    match greeting {
        Greeting::Fresh(hello)
            if observed()
                && hello.pointer("/agentCapabilities/mcpCapabilities/http")
                    == Some(&serde_json::Value::Bool(true)) =>
        {
            Ok(())
        }
        Greeting::Existing
            if observed() && resume.is_some_and(|id| owned(id) || reopening || completed) =>
        {
            Ok(())
        }
        Greeting::Existing => Err(SetupFailure::Unverified),
        Greeting::Fresh(_) => Err(SetupFailure::Unsupported(
            "runtime cannot establish the required provider tools",
        )),
    }
}

// formal: blocked — Check native tool eligibility at the exact greeting transition. | JSON capability, retained binding and owner callbacks | Fresh setup requires explicit HTTP; an existing setup requires an exact admitted session even with a durable receipt. | fresh_and_resumed_sessions_receive_only_explicit_negotiated_channel_tool
pub fn access_tool<F: std::ops::Deref<Target = serde_json::Value>>(
    greeting: &Greeting<F>,
    resume: Option<&str>,
    completed: bool,
    rebinds: impl Fn(&str) -> bool,
    owned: impl Fn(&str) -> bool,
) -> Result<(), SetupFailure> {
    match greeting {
        Greeting::Fresh(hello)
            if hello.pointer("/agentCapabilities/mcpCapabilities/http")
                == Some(&serde_json::Value::Bool(true)) =>
        {
            Ok(())
        }
        Greeting::Existing if resume.is_some_and(|id| owned(id) || rebinds(id) || completed) => {
            Ok(())
        }
        Greeting::Existing => Err(SetupFailure::Unverified),
        Greeting::Fresh(_) => Err(SetupFailure::Unsupported(
            "runtime cannot establish the required service access request tool",
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupFailure {
    Unverified,
    Unsupported(&'static str),
}
