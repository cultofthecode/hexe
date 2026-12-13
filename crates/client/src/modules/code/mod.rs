//! Hexe Code: work with coding agents on a project. Its sidebar and main pane stay empty until
//! its first features arrive.

use gpui::{AnyElement, App, IntoElement, SharedString, Window, prelude::*};
use rustcn::prelude::*;

use crate::shell::Module;

/// The root of Hexe Code.
#[derive(Debug)]
pub struct CodeModule;

impl Module for CodeModule {
    fn name(&self) -> SharedString {
        "Hexe Code".into()
    }

    fn icon(&self) -> IconName {
        IconName::SquareTerminal
    }

    fn sidebar(&self, _: &mut Window, _: &mut App) -> AnyElement {
        SidebarContent::new().into_any_element()
    }

    fn main_pane(&self, _: &mut Window, _: &mut App) -> AnyElement {
        Empty::new()
            .size_full()
            .child(
                EmptyHeader::new()
                    .child(
                        EmptyMedia::new()
                            .variant(EmptyMediaVariant::Icon)
                            .child(Icon::new(IconName::SquareTerminal)),
                    )
                    .child(EmptyTitle::new().child("No sessions yet"))
                    .child(EmptyDescription::new().child("Your agent sessions will show here.")),
            )
            .into_any_element()
    }
}
