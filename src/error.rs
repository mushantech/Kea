//! Sanitized failures. Never include headers, provider replies or file contents.
use reqwest::StatusCode;
use std::fmt;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Problem(pub StatusCode, pub &'static str);
pub type Result<T> = std::result::Result<T, Problem>;

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.1)
    }
}
impl std::error::Error for Problem {}
impl From<std::io::Error> for Problem {
    fn from(_: std::io::Error) -> Self {
        STORAGE
    }
}
impl From<git2::Error> for Problem {
    fn from(_: git2::Error) -> Self {
        GIT
    }
}

pub const INVALID: Problem = Problem(
    StatusCode::BAD_REQUEST,
    "Invalid input. Check names, arguments and paths.",
);
pub const STORAGE: Problem = Problem(
    StatusCode::INTERNAL_SERVER_ERROR,
    "Cannot access local state. Check ownership, permissions and disk space.",
);
pub const LARGE: Problem = Problem(
    StatusCode::PAYLOAD_TOO_LARGE,
    "The request still exceeds the provider window. Shorten it or use a new session.",
);
pub const GIT: Problem = Problem(
    StatusCode::CONFLICT,
    "Cannot update the method repository. Check harness history and retry against its latest revision.",
);
pub const BUSY: Problem = Problem(
    StatusCode::CONFLICT,
    "Session busy. Wait for the current request or select a different session.",
);
pub const NETWORK: Problem = Problem(
    StatusCode::BAD_GATEWAY,
    "Provider connection interrupted. Check the endpoint and your network, then inspect history before retrying.",
);
pub const SECRET: Problem = Problem(
    StatusCode::FORBIDDEN,
    "Private credential detected. Remove it from the input or tool data before retrying.",
);
pub const CONFIG: Problem = Problem(
    StatusCode::BAD_REQUEST,
    "Check the provider URL, model and key using kea init. Use HTTPS or a loopback address.",
);
pub const UNCONFIGURED: Problem = Problem(
    StatusCode::NOT_FOUND,
    "Run kea init to configure the provider, model and API key.",
);
pub const CANCELED: Problem = Problem(
    StatusCode::CONFLICT,
    "Interrupted. Inspect your project and history before continuing.",
);
