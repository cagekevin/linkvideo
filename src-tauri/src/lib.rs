//! Tauri 入口：先 `boot()` 再建窗口；本段不注册业务命令。
pub mod adapters;
pub mod app;
pub mod commands;
pub mod domain;

use std::sync::{Arc, OnceLock};

use adapters::log::Level;
use app::notify::NotifySink;
use tauri_plugin_notification::NotificationExt;

/// 系统通知实现：`boot` 阶段还没有 `AppHandle`，窗口 `setup` 后补上。
///
/// `app::notify` 只认 `NotifySink`，因此 `app` 不依赖 Tauri、`adapters` 也不反向依赖 `app`
/// （plan §4.1）。
#[derive(Default)]
struct TauriNotifier {
    handle: OnceLock<tauri::AppHandle>,
}

impl NotifySink for TauriNotifier {
    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        let Some(app) = self.handle.get() else {
            return Err("窗口尚未就绪".into());
        };
        app.notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .map_err(|error| error.to_string())
    }
}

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
    let runner = Arc::clone(&boot.runner);
    let shutdown = Arc::clone(&boot.runner);
    let service = Arc::clone(&boot.service);
    let notifier = Arc::new(TauriNotifier::default());

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::AppHandles::new(service))
        .invoke_handler(tauri::generate_handler![commands::state::get_state])
        .setup(move |app| {
            // 通知只在队列从「忙」转到「闲」时发；这里把系统通道交给 Runner。
            if notifier.handle.set(app.handle().clone()).is_ok() {
                runner.set_notify_sink(notifier.clone());
            }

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
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |_app, event| {
            // 关最后窗口、Cmd+Q、菜单退出都会到这里；最多等正在提交的那条 5 秒。
            if let tauri::RunEvent::ExitRequested { .. } = event {
                shutdown.shutdown();
            }
        });
}
