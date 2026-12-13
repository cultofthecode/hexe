//! The Hexe desktop app: one GPUI window with the module rail, connected to the local runner.

mod features;
mod local_runner;
mod modules;
mod rpc;
mod shell;

use features::settings;
use gpui::{App, Application, Entity};

/// Starts the runtime for runner I/O, loads the settings, connects to the local runner in the
/// background and opens the window.
fn main() {
    Application::new()
        .with_assets(rustcn::Assets)
        .run(|cx: &mut App| {
            rustcn::init(cx);
            rpc::init(cx);
            settings::init(cx);
            shell::quit_on_termination_signal(cx);
            let runner = rpc::Endpoint::local_runner(settings::keep_runner_running(cx), cx);
            follow_keep_runner_running(runner.clone(), cx);
            shell::open_window(modules::all(), settings::rail_button(cx), runner, cx);
            cx.activate(true);
        });
}

/// Tells `runner` each time the setting "Keep Hexe Runner running after the app closes" changes.
fn follow_keep_runner_running(runner: Entity<rpc::Endpoint>, cx: &mut App) {
    settings::observe_keep_runner_running(cx, move |keep_running, cx| {
        runner.update(cx, |runner, cx| runner.set_keep_running(keep_running, cx));
    });
}
