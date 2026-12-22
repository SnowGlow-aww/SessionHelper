use super::{clamp, clamp_usage, defaults, merge, merge_usage, usage_defaults};
use crate::context::{Reply, State};
use crate::contract::*;
use crate::{files, i18n, t};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// 全部设置。改动立即写入 `settings.json` 并通知订阅者；界面语言随之更新。
pub struct Store {
    /// 演示与测试时没有，不读写磁盘
    path: Option<PathBuf>,
    /// 系统语言，按优先次序
    preferred: Mutex<Vec<String>>,
    state: State<SettingsState>,
    /// 更改须依次进行
    turn: Mutex<()>,
}

impl Store {
    /// 读取数据文件夹中的设置。文件无法识别时改名保留，从默认值开始。
    pub fn open(folder: &Path, languages: Vec<String>) -> Self {
        let path = folder.join("settings.json");
        let found = files::object(&path).map(Value::Object).and_then(|file| read(&file));
        if found.is_none() && path.exists() {
            files::set_aside(&path);
        }
        let (app, usage) = found.unwrap_or_else(|| (defaults(), None));
        Self::build(Some(path), app, usage.unwrap_or_else(usage_defaults), languages)
    }

    /// 只存于内存，供演示与测试使用
    pub fn memory(app: AppSettings, usage: UsageSettings) -> Self {
        Self::build(None, app, usage, vec![])
    }

    fn build(path: Option<PathBuf>, app: AppSettings, usage: UsageSettings, languages: Vec<String>) -> Self {
        let language = resolve(app.appearance.language, &languages);
        // 测试同时运行，不使其互相影响
        if path.is_some() || !cfg!(test) {
            i18n::set_application(language);
        }
        Store { path, preferred: Mutex::new(languages), state: State::new(SettingsState { revision: 1, app, usage, language }), turn: Mutex::new(()) }
    }

    pub fn get(&self) -> Arc<SettingsState> {
        self.state.get()
    }

    pub fn watch(&self) -> watch::Receiver<Arc<SettingsState>> {
        self.state.watch()
    }

    /// 更改设置：先限制取值，再写入磁盘。写入失败时更改仍在本次运行中有效，并返回原因。
    pub fn update(&self, change: impl FnOnce(&mut AppSettings, &mut UsageSettings)) -> Reply<()> {
        let _turn = self.turn.lock().unwrap();
        let mut next = (*self.state.get()).clone();
        change(&mut next.app, &mut next.usage);
        clamp(&mut next.app);
        clamp_usage(&mut next.usage);
        next.language = resolve(next.app.appearance.language, &self.preferred.lock().unwrap());
        let language = next.language;
        if !self.state.set(next) {
            return Ok(());
        }
        if self.path.is_some() || !cfg!(test) {
            i18n::set_application(language);
        }
        let Some(path) = &self.path else { return Ok(()) };
        files::replace(path, self.export().as_bytes()).map_err(|error| ErrorInfo::new(ErrorCode::Io, t!("设置未能保存：{0}", error)))
    }

    /// 系统语言改变
    pub fn set_languages(&self, languages: Vec<String>) {
        *self.preferred.lock().unwrap() = languages;
        let _ = self.update(|_, _| ());
    }

    /// 与 macOS 版的导出文件相同：键按字母排序，两格缩进，整数不写小数点
    pub fn export(&self) -> String {
        let now = self.state.get();
        let mut file = json!({ "app": now.app, "usage": now.usage, "version": 1 });
        tidy(&mut file);
        file.sort_all_objects();
        format!("{file:#}\n")
    }

    /// 导入，返回没有照搬的项。不是设置文件时为 `None`，不作更改。
    pub fn import(&self, data: &[u8], home: &Path) -> Option<Reply<Vec<String>>> {
        let file: Value = serde_json::from_slice(data).ok()?;
        let (mut app, usage) = read(&file)?;
        let mut notes = vec![];
        let missing = |folder: &str| !folder.is_empty() && !{ let path = files::expand(folder, home); path.is_absolute() && path.is_dir() };
        if missing(&app.tools.claude_folder) {
            notes.push(t!("Claude Code 的数据文件夹“{0}”在本机不存在，已改用默认位置", app.tools.claude_folder));
            app.tools.claude_folder.clear();
        }
        if missing(&app.backups.folder) {
            notes.push(t!("备份文件夹“{0}”在本机不存在，须重新选择", app.backups.folder));
            app.backups.folder.clear();
        }
        // 缩短保留天数会清除较早的明细，文件中没有写明时沿用现有的
        let keeps = file["usage"].get("retainDays").is_none();
        Some(self.update(|current, stats| {
            *current = app;
            if let Some(mut next) = usage {
                if keeps {
                    next.retain_days = stats.retain_days;
                }
                *stats = next;
            }
        }).map(|()| notes))
    }

    /// 恢复默认，保留天数除外
    pub fn reset(&self) -> Reply<()> {
        self.update(|app, usage| {
            let retained = usage.retain_days;
            (*app, *usage) = (defaults(), usage_defaults());
            usage.retain_days = retained;
        })
    }
}

fn resolve(choice: LanguageChoice, preferred: &[String]) -> Language {
    match choice {
        LanguageChoice::Chinese => Language::Chinese,
        LanguageChoice::English => Language::English,
        LanguageChoice::System => i18n::resolve(preferred),
    }
}

/// 文件中须有 app 一节；usage 可以没有
fn read(file: &Value) -> Option<(AppSettings, Option<UsageSettings>)> {
    Some((merge(file.get("app").filter(|app| app.is_object())?)?, file.get("usage").and_then(merge_usage)))
}

/// 没有小数部分的数写作整数
fn tidy(value: &mut Value) {
    match value {
        Value::Number(number) => {
            if let Some(real) = number.as_f64().filter(|real| number.is_f64() && real.fract() == 0.0 && real.abs() < 1e15) {
                *value = json!(real as i64);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(tidy),
        Value::Object(map) => map.values_mut().for_each(tidy),
        _ => {}
    }
}
