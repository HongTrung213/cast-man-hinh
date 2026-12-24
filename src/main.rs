#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code))]

mod cursor;
#[cfg(not(windows))]
mod demo;
mod hub;
mod mp4;
mod server;
mod settings;
mod timeline;
mod view;
#[cfg(windows)]
mod win;

fn main() {
    #[cfg(windows)]
    win::main();
    #[cfg(not(windows))]
    demo::main();
}
