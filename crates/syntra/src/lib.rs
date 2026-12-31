mod boot;
pub mod owner;
pub use boot::{data_folder, prepare_data_folder};
#[cfg(windows)]
pub use boot::activate_running;
mod desktop;
mod notifications;
#[cfg(windows)]
pub use notifications::identity as notification_identity;
#[cfg(windows)]
mod helper;
mod hosts;
pub mod locale;
mod library;
pub mod runtime;
pub mod shell;
mod targets;
pub mod update;
