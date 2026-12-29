use async_trait::async_trait;

use super::EnvironmentVariable;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicValueScanError {
    Secret { variable: String },
    Unavailable,
}

/// Deployment-owned detection policy for plain configuration made public.
#[async_trait]
pub trait PublicValueScanner: std::fmt::Debug + Send + Sync {
    async fn scan(&self, variables: &[EnvironmentVariable]) -> Result<(), PublicValueScanError>;
}

/// Deterministic fixture that matches supplied patterns in sample values.
#[doc(hidden)]
#[derive(Debug)]
pub struct PublicValueTestScanner<const N: usize>(pub [String; N]);

#[async_trait]
impl<const N: usize> PublicValueScanner for PublicValueTestScanner<N> {
    async fn scan(&self, variables: &[EnvironmentVariable]) -> Result<(), PublicValueScanError> {
        for variable in variables {
            if self
                .0
                .iter()
                .any(|pattern| !pattern.is_empty() && variable.value.contains(pattern))
            {
                return Err(PublicValueScanError::Secret {
                    variable: variable.name.clone(),
                });
            }
        }
        Ok(())
    }
}
