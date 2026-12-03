//! Tauri 入口：先 `boot_with_events` 再建窗口；命令在 `commands/`，这里只做装配。
pub mod adapters;
pub mod app;
pub mod commands;
pub mod domain;

use std::sync::{Arc, OnceLock};

use adapters::log::Level;
use app::events::{Event, EventSink};
use app::notify::NotifySink;
use serde_json::json;
use tauri::Emitter;
use tauri_plugin_notification::NotificationExt;

/// 事件 → Tauri 通道（plan §0.6 / §5.2）。
///
/// payload 只带界面需要的字段：`task:changed` 不再带 `status`，界面拿不到业务值就不会自己算。
/// 窗口就绪前发出的事件丢弃，挂载时的 `get_state` 会补齐。
#[derive(Default)]
struct TauriSink {
    handle: OnceLock<tauri::AppHandle>,
}

impl EventSink for TauriSink {
    fn send(&self, event: Event) {
        let Some(app) = self.handle.get() else {
            return;
        };
        let (channel, payload) = match event {
            Event::Changed { id, .. } => ("task:changed", json!({ "type": "changed", "id": id })),
            Event::Deleted { id } => ("task:deleted", json!({ "type": "deleted", "id": id })),
            Event::BulkChanged => ("task:bulk_changed", json!({ "type": "bulk_changed" })),
            Event::PublishProgress {
                batch_id,
                done,
                total,
            } => (
                "publish:progress",
                json!({ "type": "publish_progress", "batchId": batch_id, "done": done, "total": total }),
            ),
            Event::PublishDone { batch_id } => (
                "publish:done",
                json!({ "type": "publish_done", "batchId": batch_id }),
            ),
            Event::Paused { reason } => (
                "queue:paused",
                json!({ "type": "paused", "reason": reason }),
            ),
            Event::Resumed => ("queue:resumed", json!({ "type": "resumed" })),
            Event::StorageFailed { problem } => (
                "queue:storage_failed",
                json!({ "type": "storage_failed", "problem": problem }),
            ),
            Event::OnlineChanged { online } => (
                "net:online_changed",
                json!({ "type": "online_changed", "online": online }),
            ),
        };
        let _ = app.emit(channel, payload);
    }
}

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
    // 事件 sink 先建，`boot` 里的事件从第一刻起就有落点；窗口 `setup` 后补 handle。
    let sink = Arc::new(TauriSink::default());
    let boot = match app::startup::boot_with_events(sink.clone()) {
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
    let sink_for_setup = Arc::clone(&sink);

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::AppHandles::new(service))
        .invoke_handler(tauri::generate_handler![
            commands::state::get_state,
            commands::composer::inspect_assets,
            commands::composer::paste_image,
            commands::composer::quote,
            commands::composer::converge_params,
            commands::composer::create_tasks,
        ])
        .setup(move |app| {
            // 事件与通知都等窗口就绪后再装 handle：`boot` 阶段还没有 `AppHandle`。
            let _ = sink_for_setup.handle.set(app.handle().clone());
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
