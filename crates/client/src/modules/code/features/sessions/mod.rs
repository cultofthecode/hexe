//! The `sessions` slice of Hexe Code: start an agent session on a local project and list the
//! started sessions in the sidebar.

mod actions;
mod handler;
mod state;
mod view;

use gpui::{App, AppContext, Entity};

use crate::rpc::Endpoint;
use state::SessionsState;
pub use view::{NewSessionView, SessionListView};

/// The session list and the new-session form, which share one state and start sessions on
/// `runner`.
pub fn views(
    runner: Entity<Endpoint>,
    cx: &mut App,
) -> (Entity<SessionListView>, Entity<NewSessionView>) {
    let state = cx.new(|_| SessionsState::default());
    let list = cx.new(|cx| SessionListView::new(state.clone(), cx));
    let form = cx.new(|cx| NewSessionView::new(state, runner, cx));
    (list, form)
}
