// Keep a Windows console window from opening alongside in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // If git invoked the app as its password helper, do only that and exit without opening a window.
    ctxcairn_app_lib::run_askpass_helper();
    ctxcairn_app_lib::run()
}
