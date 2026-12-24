//! Definitions that move to `cma-operation-runner`.

use super::*;

pub(crate) struct MemberPage {
    pub members: Vec<Member>,
    pub truncated: bool,
}
