//! Agent adapters. Each adapter starts its unmodified agent, maps the agent's output to
//! [`SessionEvent`](hexe_shared::protocol::sessions::SessionEvent)s and stops the agent cleanly.
//! Runner features start agents only through this module.

mod claude;

pub(crate) use claude::ClaudeSession;
