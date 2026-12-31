pub mod api;
pub mod crypto;
pub mod models;
pub mod types;

pub use api::*;
pub use crypto::*;
pub use models::*;
pub use types::*;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MeshError {
    #[error("cryptographic error: {0}")]
    Crypto(String),

    #[error("capability token rejected: {0}")]
    InvalidToken(String),

    #[error("security invariant violation: {0}")]
    SecurityViolation(String),

    #[error("runner not allowed: {0}")]
    RunnerNotAllowed(String),

    #[error("guardrail blocked execution: {0}")]
    GuardrailBlocked(String),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("network error: {0}")]
    Network(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("not found: {0}")]
    NotFound(String),
}
