//! Phần chung của hai app: CastManHinh (xem trong mạng LAN) và LivestreamManHinh (phát lên YouTube, Facebook, Twitch).
#![cfg_attr(not(windows), allow(dead_code))]

mod canvas;
mod cursor;
#[cfg(not(windows))]
mod demo;
mod hub;
pub mod live;
mod mp4;
mod rate;
mod server;
mod settings;
mod tiles;
mod timeline;
mod view;
#[cfg(windows)]
mod win;

/// Điểm vào của app cast.
pub fn cast() {
    #[cfg(windows)]
    win::main();
    #[cfg(not(windows))]
    demo::main();
}

/// Điểm vào của app livestream.
pub fn livestream() {
    #[cfg(windows)]
    win::live::main();
    #[cfg(not(windows))]
    eprintln!("App livestream chỉ chạy trên Windows. Để thử phần gửi: cargo run --example gui_file");
}
