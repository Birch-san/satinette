//! Bridge to a running Affinity via its local MCP scripting server.

pub mod affinity;
pub mod mcp;

pub use affinity::{Affinity, BridgeError, PollState, Snapshot};
