//! Definitions that move to `cma-conversation-service`.

/// The protocol paths covered by semantic close observations in this slice.
#[derive(Clone, Copy, Debug)]
pub enum ContractKind {
    Agui,
    Responses,
    ResponsesV2,
}

impl ContractKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Agui => "agui",
            Self::Responses => "responses",
            Self::ResponsesV2 => "responses_v2",
        }
    }
}
