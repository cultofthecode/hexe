//! The modules of the app. Each module's root gives the shell its name, icon, sidebar and main
//! pane through [`Module`].

mod code;

use crate::shell::Module;

/// Every module, in the order of the rail.
pub fn all() -> Vec<Box<dyn Module>> {
    vec![Box::new(code::CodeModule)]
}
