//! 由会话编号查出名称与打开链接，供用量按会话列出。只读各工具写在本机的记录。

use super::claude::{self, is_local, record_folders};
use super::sqlite::{Reader, Stamps};
use super::transcript::{names, read, text, Stamp};
use super::{antigravity, codex, title};
use crate::files::{self, Paths};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct NameEntry {
    pub name: String,
    pub link: Option<String>,
}

/// 内部按文件的大小与时间缓存
pub struct SessionNames {
    claude: PathBuf,
    desktops: Vec<PathBuf>,
    codex: PathBuf,
    antigravity: Vec<PathBuf>,
    /// 桌面版的记录：所属的会话与名称
    records: HashMap<PathBuf, (Stamp, Option<(String, NameEntry)>)>,
    /// 终端会话改名时另存的文件；找过而没有的为 `None`，不再查找
    titles: HashMap<String, Option<PathBuf>>,
    index: Option<(Stamp, HashMap<String, String>)>,
    summaries: HashMap<PathBuf, (Stamps, HashMap<String, String>)>,
}

impl SessionNames {
    /// claude_folder 为设置中指定的数据文件夹，空为默认位置
    pub fn new(paths: &Paths, claude_folder: &str) -> Self {
        let home = &paths.home;
        let claude = if claude_folder.is_empty() { claude::data_folder(home) } else { files::expand(claude_folder, home) };
        Self::with(claude, claude::desktop_folders(home), codex::data_folder(home), antigravity::data_folders(&home.join(".gemini")))
    }

    fn with(claude: PathBuf, desktops: Vec<PathBuf>, codex: PathBuf, antigravity: Vec<PathBuf>) -> Self {
        SessionNames { claude, desktops, codex, antigravity, records: HashMap::new(), titles: HashMap::new(), index: None, summaries: HashMap::new() }
    }

    /// 参数为（核心库的 appType，会话编号），键为会话编号；查不到的不出现在结果中
    pub fn names(&mut self, sessions: &[(String, String)]) -> HashMap<String, NameEntry> {
        let wanted = |app: &str| -> HashSet<&str> { sessions.iter().filter(|(tool, _)| tool == app).map(|(_, id)| id.as_str()).collect() };
        let mut result = HashMap::new();
        self.claude_names(&wanted("claude"), &mut result);
        self.codex_names(&wanted("codex"), &mut result);
        self.antigravity_names(&wanted("agy"), &mut result);
        result
    }

    fn claude_names(&mut self, ids: &HashSet<&str>, result: &mut HashMap<String, NameEntry>) {
        if ids.is_empty() {
            return;
        }
        let mut found: Vec<(Stamp, PathBuf)> = vec![];
        for folder in record_folders(&self.desktops) {
            let records = names(&folder).into_iter().filter(|name| name.starts_with("local_") && name.ends_with(".json")).map(|name| folder.join(name));
            found.extend(records.filter_map(|path| Some((Stamp::of(&path)?, path))));
        }
        self.records.retain(|path, _| found.iter().any(|(_, known)| known == path));
        // 几个数据目录中都有的，以较新的为准
        found.sort_by_key(|(stamp, _)| stamp.modified);
        for (stamp, path) in found {
            if self.records.get(&path).is_none_or(|(known, _)| *known != stamp) {
                self.records.insert(path.clone(), (stamp, desktop_name(&path)));
            }
            if let Some((session, entry)) = self.records[&path].1.as_ref().filter(|(session, _)| ids.contains(session.as_str())) {
                result.insert(session.clone(), entry.clone());
            }
        }
        // 终端会话没有桌面版记录，名称取自改名时另存的文件
        let missing: Vec<&str> = ids.iter().filter(|id| !result.contains_key(**id)).copied().collect();
        let projects = if missing.iter().any(|id| !self.titles.contains_key(*id)) { names(&self.claude.join("projects")) } else { vec![] };
        for id in missing {
            let path = self.titles.entry(id.into()).or_insert_with(|| {
                let place = |project: &String| self.claude.join("projects").join(project).join(id).join("custom-title.json");
                projects.iter().map(place).find(|path| path.is_file())
            });
            let title = path.as_ref().and_then(|path| text(&files::object(path)?, "customTitle").map(str::to_string));
            if let Some(name) = title {
                result.insert(id.into(), NameEntry { name, link: None });
            }
        }
    }

    fn codex_names(&mut self, ids: &HashSet<&str>, result: &mut HashMap<String, NameEntry>) {
        if ids.is_empty() {
            return;
        }
        let path = self.codex.join("session_index.jsonl");
        let Some(stamp) = Stamp::of(&path) else { return self.index = None };
        if self.index.as_ref().is_none_or(|(known, _)| *known != stamp) {
            if let Some(bytes) = read(&path, 0, stamp.size) {
                self.index = Some((stamp, codex::indexed(&bytes)));
            }
        }
        let Some((_, known)) = &self.index else { return };
        for id in ids {
            if let Some(name) = known.get(*id) {
                result.insert(id.to_string(), NameEntry { name: name.clone(), link: Some(format!("codex://threads/{id}")) });
            }
        }
    }

    fn antigravity_names(&mut self, ids: &HashSet<&str>, result: &mut HashMap<String, NameEntry>) {
        if ids.is_empty() {
            return;
        }
        for root in &self.antigravity {
            let path = root.join("conversation_summaries.db");
            let Some(stamps) = Stamps::of(&path) else { continue };
            if self.summaries.get(root).is_none_or(|(known, _)| *known != stamps) {
                if let Some(rows) = Reader::open(&path).and_then(|reader| reader.rows("SELECT conversation_id, title FROM conversation_summaries", &[])) {
                    let titles = rows.iter().filter_map(|row| Some((row.text(0)?.to_string(), title(row.text(1)?)?))).collect();
                    self.summaries.insert(root.clone(), (stamps, titles));
                }
            }
            for (id, name) in self.summaries.get(root).into_iter().flat_map(|(_, titles)| titles).filter(|(id, _)| ids.contains(id.as_str())) {
                result.insert(id.clone(), NameEntry { name: name.clone(), link: None });
            }
        }
    }
}

fn desktop_name(path: &Path) -> Option<(String, NameEntry)> {
    let record = files::object(path).filter(is_local)?;
    let host = path.file_stem()?.to_str()?;
    let entry = NameEntry { name: text(&record, "title")?.into(), link: Some(format!("claude://claude.ai/epitaxy/{host}")) };
    Some((text(&record, "cliSessionId")?.into(), entry))
}

#[cfg(test)]
mod tests;
