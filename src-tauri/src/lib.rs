//! Tauri 入口：先 `boot()` 再建窗口；本段不注册业务命令。
pub mod adapters;
pub mod app;
pub mod commands;
pub mod domain;

use std::sync::Arc;

use adapters::log::Level;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let boot = match app::startup::boot() {
        Ok(boot) => boot,
        Err(failure) => {
            eprintln!("{}", failure.report());
            std::process::exit(failure.exit_code);
        }
    };

    let catalog = Arc::clone(&boot.catalog);
    let codes = boot.catalog_codes.clone();
    let log = boot.state.log.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(move |_app| {
            // 窗口起来后只刷一次；不阻塞启动，不自动重试。
            std::thread::spawn(move || {
                if let Err(problems) = catalog.refresh(&codes, true, &log) {
                    for problem in problems {
                        log.line(
                            Level::Warn,
                            "",
                            "upstream_error",
                            &[("body", &problem.message)],
                        );
                    }
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
