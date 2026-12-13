//! The Hexe desktop app: one GPUI window with the module rail, connected to the local runner.

mod local_runner;
mod modules;
mod rpc;
mod shell;

use gpui::{App, Application};

/// Starts the runtime for runner I/O, connects to the local runner in the background and opens
/// the window.
fn main() {
    Application::new()
        .with_assets(rustcn::Assets)
        .run(|cx: &mut App| {
            rustcn::init(cx);
            rpc::init(cx);
            shell::quit_on_termination_signal(cx);
            let runner = rpc::Endpoint::local_runner(cx);
            shell::open_window(modules::all(), runner, cx);
            cx.activate(true);
        });
}
