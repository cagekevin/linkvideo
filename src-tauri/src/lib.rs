//! Tauri 入口：先 `boot()` 再建窗口；本段不注册业务命令。
pub mod adapters;
pub mod app;
pub mod commands;
pub mod domain;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _boot = match app::startup::boot() {
        Ok(boot) => boot,
        Err(failure) => {
            eprintln!("{}", failure.report());
            std::process::exit(failure.exit_code);
        }
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
