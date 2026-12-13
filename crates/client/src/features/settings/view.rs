//! The settings button on the module rail and the settings dialog it opens.

use gpui::{Context, IntoElement, Render, Window, div, prelude::*};
use hexe_shared::RUNNER_NAME;
use rustcn::prelude::*;

use super::Settings;

/// The gear button at the bottom of the module rail, and the settings dialog it opens.
#[derive(Debug)]
pub(super) struct SettingsButton {
    open: bool,
}

impl SettingsButton {
    /// A closed dialog that redraws when the settings change.
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<Settings>(|_, cx| cx.notify()).detach();
        Self { open: false }
    }

    /// Opens or closes the dialog.
    fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        cx.notify();
    }

    /// The gear button, with "Settings" in a tooltip.
    fn button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let button = SidebarMenuButton::new()
            .id("settings")
            .on_click(cx.listener(|this, _, _, cx| this.set_open(true, cx)))
            .child(Icon::new(IconName::Settings));
        SidebarMenu::new().child(
            SidebarMenuItem::new().child(
                Tooltip::new()
                    .id("settings-tooltip")
                    .side(TooltipSide::Right)
                    .trigger(button)
                    .child("Settings"),
            ),
        )
    }

    /// The settings dialog.
    fn dialog(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        Dialog::new()
            .id("settings-dialog")
            .open(self.open)
            .title("Settings")
            .on_close(move |_, cx| this.update(cx, |this, cx| this.set_open(false, cx)))
            .child(keep_runner_running_field(super::keep_runner_running(cx)))
    }
}

/// The switch for "Keep Hexe Runner running after the app closes", with what it does.
fn keep_runner_running_field(checked: bool) -> impl IntoElement {
    Field::new()
        .orientation(FieldOrientation::Horizontal)
        .child(
            FieldContent::new()
                .child(
                    FieldLabel::new()
                        .child(format!("Keep {RUNNER_NAME} running after the app closes")),
                )
                .child(FieldDescription::new().child(format!(
                    "When this is off, {RUNNER_NAME} stops its agent sessions a few seconds \
                     after the last Hexe window closes. A change takes effect when the app closes."
                ))),
        )
        .child(
            Switch::new()
                .id("keep-runner-running")
                .checked(checked)
                .on_change(|checked, _, cx| super::set_keep_runner_running(checked, cx)),
        )
}

impl Render for SettingsButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().child(self.button(cx)).child(self.dialog(cx))
    }
}
