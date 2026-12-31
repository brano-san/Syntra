#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(target_os = "linux")]
#[path = "window/scenarios.rs"]
mod scenarios;

#[cfg(target_os = "linux")]
fn main() {
    scenarios::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {}
