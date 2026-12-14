//! Hexe Code: work with coding agents on a project. Its sidebar lists the sessions, and its main
//! pane starts a new one or shows the output of the selected one.

mod features;

use gpui::{AnyElement, App, Entity, IntoElement, SharedString, Window};
use rustcn::prelude::*;

use crate::rpc::Endpoint;
use crate::shell::Module;
use features::sessions::{self, SessionListView, SessionsPaneView};

/// The root of Hexe Code.
#[derive(Debug)]
pub struct CodeModule {
    session_list: Entity<SessionListView>,
    sessions_pane: Entity<SessionsPaneView>,
}

impl CodeModule {
    /// Hexe Code with its features, which reach the runner through `runner`, and their keys.
    pub fn new(runner: Entity<Endpoint>, cx: &mut App) -> Self {
        let (session_list, sessions_pane) = sessions::views(runner, cx);
        sessions::bind_keys(&sessions_pane, cx);
        Self {
            session_list,
            sessions_pane,
        }
    }
}

impl Module for CodeModule {
    fn name(&self) -> SharedString {
        "Hexe Code".into()
    }

    fn icon(&self) -> IconName {
        IconName::SquareTerminal
    }

    fn sidebar(&self, _: &mut Window, _: &mut App) -> AnyElement {
        self.session_list.clone().into_any_element()
    }

    fn main_pane(&self, _: &mut Window, _: &mut App) -> AnyElement {
        self.sessions_pane.clone().into_any_element()
    }
}
