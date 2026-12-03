//! 预设：一个 `manifest.json` + 每个预设一个素材子目录。
//!
//! 为什么存在：常用提示词要一键取用，素材跟提示词一起存（PRD §5）。
//! 预设是**快照**：保存时把素材复制进 `data/presets/<id>/`，之后库文件被删也不影响它。
//!
//! 不做什么：不引用任务记录、不做引用计数、不碰 `TaskRecord`。
//! 边界：清单只由这里读写；素材校验只走 `admit::inspect`；写清单只走原子写。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::adapters::fs as afs;
use crate::adapters::root;
use crate::app::admit;
use crate::domain::ids;
use crate::domain::problem::Problem;
use crate::domain::spec::{MediaKind, Source, Spec};

/// 清单里的一条。落盘形状，字段只增不改名。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preset {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub text: String,
    #[serde(default)]
    pub assets: Vec<PresetAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PresetAsset {
    /// 相对 `data/presets/` 的路径：`<预设 id>/<序号>.<扩展名>`。
    pub file: String,
    pub kind: MediaKind,
}

/// 读清单的结果：能用的、坏掉的、以及清单整体坏掉时备份到哪。
#[derive(Debug, Default)]
pub struct Loaded {
    pub presets: Vec<Preset>,
    pub bad: Vec<BadPreset>,
    pub broken_backup: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BadPreset {
    pub index: usize,
    pub reason: String,
}

/// 保存请求：`id` 为空 = 新建。
#[derive(Debug, Clone)]
pub struct PresetDraft {
    pub id: Option<String>,
    pub name: Option<String>,
    pub text: String,
    pub images: Vec<Spec>,
}

pub struct PresetStore {
    dir: PathBuf,
}

impl PresetStore {
    pub fn new(root_path: &Path) -> Self {
        Self {
            dir: root::presets(root_path),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn manifest(&self) -> PathBuf {
        self.dir.join("manifest.json")
    }

    /// 读清单。整体坏 ⇒ 备份成 `.broken-<时间>` 并用空列表启动；单条坏 ⇒ 跳过并计数。
    pub fn load(&self, now: u64) -> Loaded {
        // 先收养上次断电留下的暂存目录，再读清单。
        self.adopt_orphans();
        let path = self.manifest();
        let Ok(text) = fs::read_to_string(&path) else {
            return Loaded::default();
        };

        let raw: Vec<serde_json::Value> = match serde_json::from_str(&text) {
            Ok(raw) => raw,
            Err(error) => {
                let backup = self.backup(&path);
                return Loaded {
                    presets: Vec::new(),
                    bad: vec![BadPreset {
                        index: 0,
                        reason: format!("清单不是预设数组：{error}"),
                    }],
                    broken_backup: backup,
                };
            }
        };

        let mut presets = Vec::new();
        let mut bad = Vec::new();
        for (index, value) in raw.iter().enumerate() {
            match serde_json::from_value::<Preset>(value.clone()) {
                Ok(preset) => presets.push(preset),
                Err(error) => bad.push(BadPreset {
                    index,
                    reason: error.to_string(),
                }),
            }
        }
        let _ = now;
        Loaded {
            presets,
            bad,
            broken_backup: None,
        }
    }

    /// 保存（新建或改）：复制到暂存目录 → 校验 → 换目录 → 写清单。
    ///
    /// 为什么不是「先删后写」：编辑已有预设时 `<id>/` 里是**旧素材**，失败回滚一不小心删的就是它。
    /// 现在的顺序保证任何失败都只删暂存目录；第 3 步（删旧 → rename）之间断电由 `load` 的收养兜住。
    pub fn save(&self, draft: PresetDraft, now: u64) -> Result<Preset, Vec<Problem>> {
        let text = draft.text.trim().to_string();
        if text.is_empty() {
            return Err(vec![Problem::missing_at(now, "text", "预设正文不能为空")]);
        }

        let mut all = self.load(now).presets;
        let id = match draft.id.clone() {
            Some(id) => {
                if !ids::is_valid_id(&id) {
                    return Err(vec![Problem::invalid_at(now, "预设 id 不合法")]);
                }
                id
            }
            None => loop {
                let candidate = ids::random_hex8(rand::random::<u32>());
                if all.iter().all(|preset| preset.id != candidate) {
                    break candidate;
                }
            },
        };

        // 素材重验：不信任前端传的 size_at_admit（plan §0.17）。
        let mut problems = Vec::new();
        let paths: Vec<PathBuf> = draft
            .images
            .iter()
            .filter_map(|spec| match &spec.source {
                Source::Local(path) => Some(path.clone()),
                Source::Url(url) => {
                    problems.push(Problem::invalid_at(
                        now,
                        format!("预设只存本地图片，已跳过 {url}"),
                    ));
                    None
                }
            })
            .collect();
        let (verified, media_problems) = admit::inspect(&paths, now);
        problems.extend(media_problems);

        let folder = self.dir.join(&id);
        // 暂存目录：源可能是旧 `<id>/` 里的副本，所以先复制到别处，最后才动 `<id>/`。
        let staging = self
            .dir
            .join(format!("{id}.tmp-{}", ids::random_hex8(rand::random::<u32>())));
        // 先建空目录：一条没有素材的预设也要有个目录可以换名过去。
        if let Err(error) = fs::create_dir_all(&staging) {
            return Err(vec![Problem::storage_at(
                now,
                format!("创建预设暂存目录失败：{}", staging.display()),
                Some(error.to_string()),
            )]);
        }
        let mut assets = Vec::with_capacity(verified.len());
        for (index, spec) in verified.iter().enumerate() {
            let Source::Local(source) = &spec.source else {
                continue;
            };
            let extension = source
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| value.to_ascii_lowercase())
                .unwrap_or_else(|| "png".to_string());
            let relative = format!("{id}/{}.{extension}", index + 1);
            let target = staging.join(format!("{}.{extension}", index + 1));
            if let Err(error) = afs::copy_file(source, &target) {
                problems.push(Problem::storage_at(
                    now,
                    format!("复制预设素材失败：{}", source.display()),
                    Some(error.to_string()),
                ));
                continue;
            }
            assets.push(PresetAsset {
                file: relative,
                kind: MediaKind::Image,
            });
        }

        if !problems.is_empty() {
            // 只删暂存：旧 `<id>/` 与清单一个字节都不动。
            let _ = fs::remove_dir_all(&staging);
            return Err(problems);
        }

        let name = draft.name.and_then(|name| {
            let trimmed = name.trim().to_string();
            if trimmed.is_empty() { None } else { Some(trimmed) }
        });
        let preset = Preset {
            id: id.clone(),
            name,
            text,
            assets,
        };

        if let Err(problem) = self.swap_dir(&folder, &staging, now) {
            // 删的仍是暂存目录：换名失败时旧 `<id>/` 还在，不能碰。
            let _ = fs::remove_dir_all(&staging);
            return Err(vec![problem]);
        }
        match all.iter_mut().find(|existing| existing.id == id) {
            Some(existing) => *existing = preset.clone(),
            None => all.push(preset.clone()),
        }
        if let Err(problem) = self.write_all(&all, now) {
            return Err(vec![problem]);
        }
        Ok(preset)
    }

    /// 换目录：Windows 上 `rename` 不能覆盖已存在目录，所以先删旧再改名。
    /// 这两步之间断电 → `<id>` 不在、`<id>.tmp-*` 在 → 由 `load` 的收养救回来。
    fn swap_dir(&self, folder: &Path, staging: &Path, now: u64) -> Result<(), Problem> {
        if folder.exists() {
            // 删的是旧 `<id>/`：新素材已经在暂存目录里，这里是唯一一处「先删后换名」。
            fs::remove_dir_all(folder).map_err(|error| {
                Problem::storage_at(
                    now,
                    format!("替换预设目录失败：{}", folder.display()),
                    Some(error.to_string()),
                )
            })?;
        }
        fs::rename(staging, folder).map_err(|error| {
            Problem::storage_at(
                now,
                format!("启用预设目录失败：{}", staging.display()),
                Some(error.to_string()),
            )
        })
    }

    /// 收养上次断电留下的 `<id>.tmp-*`：`<id>` 不存在就改名回去，存在就删掉临时目录。
    ///
    /// 没有这一步，`swap_dir` 的中间态会把整条预设的素材判成「已丢失」。
    fn adopt_orphans(&self) {
        let Ok(reader) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in reader.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some((id, _stamp)) = name.split_once(".tmp-") else {
                continue;
            };
            if !ids::is_valid_id(id) {
                continue;
            }
            let folder = self.dir.join(id);
            if folder.exists() {
                let _ = fs::remove_dir_all(entry.path());
            } else {
                let _ = fs::rename(entry.path(), &folder);
            }
        }
    }

    pub fn delete(&self, id: &str, now: u64) -> Result<(), Problem> {
        if !ids::is_valid_id(id) {
            return Err(Problem::invalid_at(now, "预设 id 不合法"));
        }
        let mut all = self.load(now).presets;
        let before = all.len();
        all.retain(|preset| preset.id != id);
        if all.len() == before {
            return Err(Problem::not_found_at(now, format!("没有预设 {id}")));
        }
        self.write_all(&all, now)?;
        // 副本删除失败只影响磁盘占用，不让「删预设」失败。
        let _ = fs::remove_dir_all(self.dir.join(id));
        Ok(())
    }

    /// 套用：正文照给，素材缺的跳过并报名字（PRD：不整条拒绝）。
    pub fn apply(&self, preset: &Preset, now: u64) -> (Vec<Spec>, Vec<String>) {
        let mut specs = Vec::new();
        let mut missing = Vec::new();
        for asset in &preset.assets {
            let path = self.dir.join(&asset.file);
            if !path.is_file() {
                missing.push(asset.file.clone());
                continue;
            }
            let (mut found, _problems) = admit::inspect(std::slice::from_ref(&path), now);
            match found.pop() {
                Some(spec) => specs.push(spec),
                None => missing.push(asset.file.clone()),
            }
        }
        (specs, missing)
    }

    /// 卡片缩略图用的绝对路径（缺文件的条目不画）。
    pub fn asset_path(&self, asset: &PresetAsset) -> PathBuf {
        self.dir.join(&asset.file)
    }

    fn write_all(&self, presets: &[Preset], now: u64) -> Result<(), Problem> {
        fs::create_dir_all(&self.dir)
            .map_err(|error| Problem::storage_at(now, "创建预设目录失败", Some(error.to_string())))?;
        let bytes = serde_json::to_vec_pretty(presets)
            .map_err(|error| Problem::invalid_at(now, format!("预设序列化失败：{error}")))?;
        afs::write_atomic_durable(&self.manifest(), &bytes)
            .map_err(|error| Problem::storage_at(now, "写入预设清单失败", Some(error.to_string())))
    }

    /// 坏清单备份：不覆盖原文件，复制一份 `.broken-<时间>`，返回备份文件名。
    fn backup(&self, path: &Path) -> Option<String> {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let name = format!("manifest.json.broken-{stamp}");
        fs::copy(path, self.dir.join(&name)).ok()?;
        Some(name)
    }
}

/// 没起名字时的显示名：正文首行前 16 个**字符**（不是字节）。
///
/// 一份文案规则只留一处 —— 与 `statusLabel` 同口径，前端不再截字。
pub fn display_name(name: Option<&str>, text: &str) -> String {
    if let Some(name) = name {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let first_line = text.lines().next().unwrap_or("").trim();
    if first_line.is_empty() {
        return "未命名".to_string();
    }
    first_line.chars().take(16).collect()
}

/// 套用预设时丢失素材的提示文案（唯一一处）。
pub fn missing_message(missing: &[String]) -> String {
    match missing.len() {
        0 => String::new(),
        1 => format!("这条预设里的 1 个素材已丢失（{}），已跳过", missing[0]),
        count => format!("这条预设里的 {count} 个素材已丢失，已跳过"),
    }
}

/// 坏条目在保存时会被丢掉：这里给出提示里要说清的那句话。
pub fn bad_notice(bad: &[BadPreset]) -> Option<String> {
    if bad.is_empty() {
        return None;
    }
    Some(format!(
        "有 {} 条预设读不出来，下次保存预设时会消失；需要的话先手工备份 manifest.json",
        bad.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;
    use crate::domain::problem::ProblemKind;

    const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

    fn store(dir: &TempDir) -> PresetStore {
        fs::create_dir_all(store_dir(dir)).unwrap();
        PresetStore::new(dir.path())
    }

    fn store_dir(dir: &TempDir) -> PathBuf {
        dir.path().join("data/presets")
    }

    fn image(dir: &TempDir, name: &str) -> Spec {
        let path = dir.path().join(name);
        fs::write(&path, PNG).unwrap();
        Spec {
            source: Source::Local(path),
            kind: MediaKind::Image,
            size_at_admit: None,
        }
    }

    fn draft(text: &str, images: Vec<Spec>) -> PresetDraft {
        PresetDraft {
            id: None,
            name: None,
            text: text.to_string(),
            images,
        }
    }

    #[test]
    fn display_name_prefers_name_then_first_line() {
        assert_eq!(display_name(Some("  开箱  "), "正文"), "开箱");
        assert_eq!(display_name(Some("   "), "第一行\n第二行"), "第一行");
        assert_eq!(display_name(None, ""), "未命名");
        let long = "一二三四五六七八九十一二三四五六七八";
        assert_eq!(display_name(None, long).chars().count(), 16);
        // 按字符截，不按字节：中文不会截出半个字。
        assert_eq!(display_name(None, long), "一二三四五六七八九十一二三四五六");
    }

    #[test]
    fn save_copies_assets_and_writes_manifest() {
        let dir = TempDir::new("presets-save");
        let store = store(&dir);
        let spec = image(&dir, "a.png");

        let saved = store.save(draft("商品展示", vec![spec]), 1).unwrap();

        let loaded = store.load(1);
        assert_eq!(loaded.presets.len(), 1);
        assert_eq!(loaded.presets[0].text, "商品展示");
        assert_eq!(loaded.presets[0].assets.len(), 1);
        let asset = store.asset_path(&loaded.presets[0].assets[0]);
        assert!(asset.is_file(), "素材被复制进预设目录");
        assert_eq!(saved.id, loaded.presets[0].id);
    }

    #[test]
    fn saving_second_time_updates_in_place() {
        let dir = TempDir::new("presets-update");
        let store = store(&dir);
        let first = store.save(draft("第一版", vec![]), 1).unwrap();

        let second = store
            .save(
                PresetDraft {
                    id: Some(first.id.clone()),
                    name: Some("改名".into()),
                    text: "第二版".into(),
                    images: vec![],
                },
                2,
            )
            .unwrap();

        assert_eq!(second.id, first.id);
        let loaded = store.load(2);
        assert_eq!(loaded.presets.len(), 1, "改不是新增");
        assert_eq!(loaded.presets[0].text, "第二版");
        assert_eq!(loaded.presets[0].name.as_deref(), Some("改名"));
    }

    #[test]
    fn empty_text_is_rejected_without_writing() {
        let dir = TempDir::new("presets-empty");
        let store = store(&dir);

        let problems = store.save(draft("   ", vec![]), 1).unwrap_err();

        assert_eq!(problems[0].kind, ProblemKind::Missing);
        assert!(!store.manifest().exists());
    }

    #[test]
    fn url_asset_is_skipped_not_fatal() {
        let dir = TempDir::new("presets-url");
        let store = store(&dir);
        let spec = Spec {
            source: Source::Url("https://example.com/a.png".into()),
            kind: MediaKind::Image,
            size_at_admit: None,
        };

        let _ = store.save(draft("正文", vec![spec]), 1).unwrap_err();

        assert!(!store.manifest().exists(), "整次保存失败，清单不动");
    }

    #[test]
    fn broken_manifest_is_backed_up_and_starts_empty() {
        let dir = TempDir::new("presets-broken");
        let store = store(&dir);
        fs::write(store.manifest(), "{not a list").unwrap();

        let loaded = store.load(1);

        assert!(loaded.presets.is_empty());
        let backup = loaded.broken_backup.expect("必须备份");
        assert!(store.dir().join(backup).is_file());
        assert!(store.manifest().is_file(), "原文件不覆盖");
    }

    #[test]
    fn bad_entry_is_skipped_and_counted() {
        let dir = TempDir::new("presets-bad-entry");
        let store = store(&dir);
        fs::write(
            store.manifest(),
            r#"[{"id":"aaaa1111","text":"好的","assets":[]},{"id":"bbbb2222","assets":[]}]"#,
        )
        .unwrap();

        let loaded = store.load(1);

        assert_eq!(loaded.presets.len(), 1);
        assert_eq!(loaded.presets[0].text, "好的");
        assert_eq!(loaded.bad.len(), 1);
        assert_eq!(loaded.bad[0].index, 1);
        assert!(bad_notice(&loaded.bad).unwrap().contains("1 条"));
    }

    #[test]
    fn delete_removes_entry_and_its_folder() {
        let dir = TempDir::new("presets-delete");
        let store = store(&dir);
        let spec = image(&dir, "a.png");
        let saved = store.save(draft("正文", vec![spec]), 1).unwrap();
        assert!(store.dir().join(&saved.id).exists());

        store.delete(&saved.id, 2).unwrap();

        assert!(store.load(2).presets.is_empty());
        assert!(!store.dir().join(&saved.id).exists(), "只删自己的子目录");
        assert!(store.delete(&saved.id, 3).is_err());
    }

    #[test]
    fn edit_keeps_assets_when_text_only() {
        // H2：编辑态只改正文时，前端把原素材的 spec 传回来；保存后素材必须还在。
        let dir = TempDir::new("presets-edit-keep");
        let store = store(&dir);
        let saved = store.save(draft("第一版", vec![image(&dir, "a.png")]), 1).unwrap();

        // 源就是预设自己那份副本（前端 `apply_preset` 拿到的就是它）。
        let copy = store.asset_path(&saved.assets[0]);
        let again = Spec {
            source: Source::Local(copy),
            kind: MediaKind::Image,
            size_at_admit: None,
        };
        let edited = store
            .save(
                PresetDraft {
                    id: Some(saved.id.clone()),
                    name: None,
                    text: "第二版".into(),
                    images: vec![again],
                },
                2,
            )
            .unwrap();

        assert_eq!(edited.assets.len(), 1, "只改正文不该把素材弄丢");
        let loaded = store.load(2);
        assert_eq!(loaded.presets[0].text, "第二版");
        assert!(store.asset_path(&loaded.presets[0].assets[0]).is_file());
    }

    #[test]
    fn failed_save_keeps_old_assets() {
        // H3：保存失败只删暂存，旧 `<id>/` 一个字节都不动。
        let dir = TempDir::new("presets-fail-keep");
        let store = store(&dir);
        let saved = store.save(draft("第一版", vec![image(&dir, "a.png")]), 1).unwrap();
        let old_asset = store.asset_path(&saved.assets[0]);
        let old_bytes = fs::read(&old_asset).unwrap();

        let problems = store
            .save(
                PresetDraft {
                    id: Some(saved.id.clone()),
                    name: None,
                    text: "第二版".into(),
                    images: vec![Spec {
                        source: Source::Local(dir.path().join("missing.png")),
                        kind: MediaKind::Image,
                        size_at_admit: None,
                    }],
                },
                2,
            )
            .unwrap_err();

        assert!(!problems.is_empty());
        assert!(old_asset.is_file(), "旧素材必须还在");
        assert_eq!(fs::read(&old_asset).unwrap(), old_bytes, "旧素材内容不能被改");
        assert_eq!(store.load(2).presets[0].text, "第一版", "清单不动");
    }

    #[test]
    fn load_adopts_orphan_tmp_dir() {
        // 换目录的第 3 步断电：旧 `<id>` 已删、tmp 还在 → 下一次 `load` 要把它收养回来。
        let dir = TempDir::new("presets-orphan");
        let store = store(&dir);
        let saved = store.save(draft("正文", vec![]), 1).unwrap();
        let folder = store.dir().join(&saved.id);
        let orphan = store.dir().join(format!("{}.tmp-deadbeef", saved.id));
        fs::rename(&folder, &orphan).unwrap();

        let loaded = store.load(2);

        assert_eq!(loaded.presets.len(), 1);
        assert!(store.dir().join(&saved.id).exists(), "孤儿目录被改名回去");
        assert!(!orphan.exists());
    }

    #[test]
    fn apply_skips_missing_assets_but_keeps_text() {
        let dir = TempDir::new("presets-apply");
        let store = store(&dir);
        let spec = image(&dir, "a.png");
        let saved = store.save(draft("正文", vec![spec]), 1).unwrap();
        let preset = store.load(1).presets.into_iter().next().unwrap();
        fs::remove_file(store.asset_path(&preset.assets[0])).unwrap();

        let (specs, missing) = store.apply(&saved, 2);

        assert!(specs.is_empty());
        assert_eq!(missing.len(), 1);
        assert!(missing_message(&missing).contains("已跳过"));
    }
}
