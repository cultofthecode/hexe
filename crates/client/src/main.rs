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
            tell_runner_on_quit(runner.clone(), cx);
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

/// When the app quits, sends the saved value of "Keep Hexe Runner running after the app closes" to
/// `runner` and waits for the answer. The app that quits last thus leaves the value saved last,
/// also when another instance changed it, and a change made just before the quit is not lost.
fn tell_runner_on_quit(runner: Entity<rpc::Endpoint>, cx: &mut App) {
    cx.on_app_quit(move |cx| {
        let keep_running = settings::saved_keep_runner_running(cx);
        let call = runner.update(cx, |runner, _| runner.keep_running_on_quit(keep_running));
        async move {
            if let Some(call) = call {
                call.await;
            }
        }
    })
    .detach();
}
