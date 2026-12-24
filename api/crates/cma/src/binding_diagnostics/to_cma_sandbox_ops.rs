//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(crate) trait LocalSource: Send + Sync {
    fn sample(&self) -> BindingHoldSample;
}
