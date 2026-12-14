//! The `sessions` slice of Hexe Code: start an agent session on a local project, list the
//! started sessions in the sidebar and show the selected session's output live in the main pane.

mod actions;
mod handler;
mod state;
mod view;

use gpui::{App, AppContext, Entity};

use crate::rpc::Endpoint;
use state::SessionsState;
use view::{NewSessionView, SessionOutputView};
pub use view::{SessionListView, SessionsPaneView};

/// The session list and the main pane, which share one state and start sessions on `runner`.
/// Also binds the keys of the slice.
pub fn views(
    runner: Entity<Endpoint>,
    cx: &mut App,
) -> (Entity<SessionListView>, Entity<SessionsPaneView>) {
    let state = cx.new(|_| SessionsState::default());
    view::bind_keys(state.clone(), cx);
    let list = cx.new(|cx| SessionListView::new(state.clone(), cx));
    let form = cx.new(|cx| NewSessionView::new(state.clone(), runner, cx));
    let output = cx.new(|cx| SessionOutputView::new(state.clone(), cx));
    let pane = cx.new(|cx| SessionsPaneView::new(state, form, output, cx));
    (list, pane)
}
