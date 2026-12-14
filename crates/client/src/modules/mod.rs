//! The modules of the app. Each module's root gives the shell its name, icon, sidebar and main
//! pane through [`Module`].

mod code;

use gpui::{App, Entity};

use crate::rpc::Endpoint;
use crate::shell::Module;

/// Every module, in the order of the rail. Their features reach the local runner through
/// `runner`.
pub fn all(runner: &Entity<Endpoint>, cx: &mut App) -> Vec<Box<dyn Module>> {
    vec![Box::new(code::CodeModule::new(runner.clone(), cx))]
}
