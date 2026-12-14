// Keep a console window from opening next to Arcmin in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Helpers start Arcmin this way to use the Star Chart tools; no window opens.
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--star-chart") => return arcmin_lib::star_chart_server(&args[2..]),
        Some("--kepler-tools") => return arcmin_lib::kepler_tools_server(&args[2..]),
        _ => {}
    }
    arcmin_lib::run()
}
