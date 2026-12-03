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
use tauri::{Emitter, Manager};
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

/// 进程级 panic hook：`run.log` 记一条，Windows 上弹对话框，然后 exit(1)。
///
/// 不接 `LogSink`：hook 拿不到它的生命周期，直接 append 文件即可 ——
/// 日志本身出错时不再 panic（那会把一次崩溃变成连环崩溃）。
fn install_panic_hook(root: std::path::PathBuf) {
    std::panic::set_hook(Box::new(move |info| {
        let text = format!("{info}");
        let line = format!("panic: {text}\n");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join("logs").join("run.log"))
        {
            use std::io::Write as _;
            let _ = file.write_all(line.as_bytes());
        }
        eprintln!("link-video: {text}");
        adapters::window::show_fatal(&format!(
            "link-video 遇到无法恢复的错误，已退出。\n\n{text}\n\n明细已写入 logs/run.log。"
        ));
        std::process::exit(1);
    }));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// 单实例名。与 `tauri.conf.json` 的 `productName`、窗口标题同一个值：
/// mutex 名、`FindWindowW` 找的窗口名、用户看到的名字三处必须一致。
const APP_NAME: &str = "link-video";

pub fn run() {
    // 单实例判定放在最前（plan 10 §0.3 ①）：判的是「本 app 有没有实例」，与 exe 放哪无关。
    // **必须早于建窗口**：WebView2 在 `setup` 之前创建，两个实例撞上时是 WebView2 先失败，
    // 表现出来是 Tauri panic + 闪退，而不是「第二个窗口没开」。
    // 第二实例不是错误 —— 把已有窗口叫到前面（必要时问一句结束卡死的），然后 exit(0)。
    let _instance = match adapters::instance::acquire(APP_NAME) {
        Ok(guard) => guard,
        Err(_) => match adapters::window::resolve_conflict(APP_NAME) {
            adapters::window::Conflict::Killed => {
                // 旧实例已结束，重试一次；仍抢不到说明是别的进程占着同名 mutex。
                match adapters::instance::acquire(APP_NAME) {
                    Ok(guard) => guard,
                    Err(_) => {
                        eprintln!("link-video: 结束旧实例后仍抢不到单实例锁，退出");
                        std::process::exit(0);
                    }
                }
            }
            _ => std::process::exit(0),
        },
    };

    // 事件 sink 先建，`boot` 里的事件从第一刻起就有落点；窗口 `setup` 后补 handle。
    let sink = Arc::new(TauriSink::default());
    let boot = match app::startup::boot_with_events(sink.clone()) {
        Ok(boot) => boot,
        Err(failure) => {
            eprintln!("{}", failure.report());
            std::process::exit(failure.exit_code);
        }
    };

    // setup 失败在 Windows GUI 子系统下既没有窗口也没有控制台，用户看到的就是「双击没反应」。
    // 从这里往后（建窗口、跑事件循环）的 panic 一律落日志 + 弹一次对话框，不再静默退出。
    install_panic_hook(boot.root.clone());

    let catalog = Arc::clone(&boot.catalog);
    let codes = boot.catalog_codes.clone();
    let log = boot.state.log.clone();
    let runner = Arc::clone(&boot.runner);
    let shutdown = Arc::clone(&boot.runner);
    let service = Arc::clone(&boot.service);
    let scope_service = Arc::clone(&boot.service);
    let marker_root = boot.root.clone();
    let marker_log = boot.state.log.clone();
    let scope_root = boot.root.clone();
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
            commands::drafts::update_draft,
            commands::drafts::copy_draft,
            commands::drafts::reorder_drafts,
            commands::drafts::apply_draft_params,
            commands::drafts::delete_tasks,
            commands::drafts::quote_publish,
            commands::drafts::publish_drafts,
            commands::tasks::retry_task,
            commands::tasks::download_task,
            commands::tasks::reveal_task,
            commands::tasks::open_output_dir,
            commands::tasks::open_log_dir,
            commands::tasks::diagnostics,
            commands::tasks::about,
            commands::settings::set_api_key,
            commands::settings::refresh_catalog,
            commands::settings::resume_queue,
            commands::settings::update_settings,
            commands::library::list_library,
            commands::library::library_thumbs,
            commands::library::add_to_library,
            commands::library::delete_library_item,
            commands::library::save_task_to_library,
            commands::library::clear_thumb_cache,
            commands::presets::list_presets,
            commands::presets::save_preset,
            commands::presets::delete_preset,
            commands::presets::apply_preset,
            commands::transfer::import_drafts,
            commands::transfer::export_drafts,
            commands::composer::preview_request,
            commands::composer::load_example,
        ])
        .setup(move |app| {
            // 事件与通知都等窗口就绪后再装 handle：`boot` 阶段还没有 `AppHandle`。
            let _ = sink_for_setup.handle.set(app.handle().clone());

            // 本地图片 / 视频的读取 scope 按真实目录授权（plan §0.8、§5.3）：
            // 静态配置表达不了便携根与自定义输出目录。
            // 目录清单只在 `root::asset_roots` 一处（plan 09 §0.4）：漏一个就是整片破图。
            let scope_dirs = adapters::root::asset_roots(&scope_root, &scope_service.output_dir());

            for dir in scope_dirs {
                match std::fs::create_dir_all(&dir)
                    .and_then(|()| std::fs::canonicalize(&dir))
                {
                    Ok(resolved) => {
                        if let Err(error) = app.asset_protocol_scope().allow_directory(resolved, true)
                        {
                            log.line(
                                Level::Warn,
                                "",
                                "cleanup",
                                &[("detail", &format!("scope 授权失败 {}: {error}", dir.display()))],
                            );
                        }
                    }
                    Err(error) => log.line(
                        Level::Warn,
                        "",
                        "cleanup",
                        &[("detail", &format!("scope 目录不可用 {}: {error}", dir.display()))],
                    ),
                }
            }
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
                // 正常退出删标记；删失败只记 WARN（plan §0.12）。
                app::startup::clear_running_marker(&marker_root, &marker_log);
            }
        });
}
