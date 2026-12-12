// Kein Konsolenfenster unter Windows (Release)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    unforget_lib::run()
}
