//! Readest for Windows, Linux and Macs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    let files = std::env::args_os().skip(1).filter(|a| a != "--autostart").map(PathBuf::from).collect();
    let dir = std::env::var_os("READEST_NATIVE_HOME").map(PathBuf::from).or_else(|| Some(dirs::data_dir()?.join("readest-native")));
    readest_native::run(gpui_platform::application(), dir, files);
}
