#![cfg_attr(not(windows), allow(dead_code))]

pub mod core;
pub mod link;
pub mod store;
pub mod view;
pub mod web;
#[cfg(windows)]
pub mod win;
