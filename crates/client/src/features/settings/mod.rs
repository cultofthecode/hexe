//! The app's settings. They are saved in the user's config directory and changed in the settings
//! dialog, which the button at the bottom of the module rail opens.

mod store;
mod view;

use gpui::{AnyView, App, AppContext, BorrowAppContext, Global};

use store::{Values, Writer};

/// The current settings, a GPUI global, and the writer that saves them.
#[derive(Debug)]
struct Settings {
    values: Values,
    writer: Writer,
}

impl Global for Settings {}

/// Loads the saved settings, or the defaults when there are none, and installs them. When the app
/// quits, it waits until the last change is saved.
pub fn init(cx: &mut App) {
    let (values, writer) = store::open();
    cx.set_global(Settings { values, writer });
    cx.on_app_quit(|cx| {
        cx.global_mut::<Settings>().writer.flush();
        async {}
    })
    .detach();
}

/// Whether Hexe Runner keeps running after the app closes.
pub fn keep_runner_running(cx: &App) -> bool {
    cx.global::<Settings>().values.keep_runner_running
}

/// Whether Hexe Runner keeps running after the app closes, as saved in the settings file. It first
/// waits until this app's last change is saved, then reads the file again, so it also sees a
/// change another app instance saved. When this app's last change could not be saved, it keeps
/// that change instead of the file. Blocks the calling thread, so the app calls it when it quits.
pub fn saved_keep_runner_running(cx: &mut App) -> bool {
    let settings = cx.global_mut::<Settings>();
    if settings.writer.flush() {
        settings.values = store::reload(settings.values);
    }
    settings.values.keep_runner_running
}

/// Calls `on_change` with the current value each time the settings change.
pub fn observe_keep_runner_running(cx: &mut App, on_change: impl Fn(bool, &mut App) + 'static) {
    cx.observe_global::<Settings>(move |cx| on_change(keep_runner_running(cx), cx))
        .detach();
}

/// The button for the bottom of the module rail. It opens the settings dialog.
pub fn rail_button(cx: &mut App) -> AnyView {
    cx.new(view::SettingsButton::new).into()
}

/// Changes whether Hexe Runner keeps running after the app closes, and saves it in the
/// background.
fn set_keep_runner_running(keep_running: bool, cx: &mut App) {
    cx.update_global::<Settings, _>(|settings, _| {
        settings.values.keep_runner_running = keep_running;
        settings.writer.save(settings.values);
    });
}
