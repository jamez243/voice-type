mod binding;
mod hook;
mod state;

pub use binding::{binding_is_usable, Binding};
pub use hook::{spawn, ActiveBindings, HookInbox};
#[cfg(target_os = "windows")]
pub use hook::SELF_INJECTED_EXTRA_INFO;
pub use state::{DictationCommand, Timing};
