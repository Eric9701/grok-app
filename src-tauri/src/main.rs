// Prevents additional console window on Windows in release
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod sftp_prompt;

fn main() {
    if std::env::var_os("ATLAS_SFTP_PROMPT").is_some() {
        std::process::exit(if sftp_prompt::answer().is_ok() { 0 } else { 1 });
    }
    grok_app_lib::run();
}
