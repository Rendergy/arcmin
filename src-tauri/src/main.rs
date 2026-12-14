// Keep a console window from opening next to Arcmin in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    arcmin_lib::run()
}
