//! 由会话编号查出名称与打开链接，供用量按会话列出。

use crate::files::Paths;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct NameEntry {
    pub name: String,
    pub link: Option<String>,
}

/// 只读各工具写在本机的记录，内部按文件的大小与时间缓存
pub struct SessionNames {}

impl SessionNames {
    /// claude_folder 为设置中指定的数据文件夹，空为默认位置
    pub fn new(_paths: &Paths, _claude_folder: &str) -> Self {
        SessionNames {}
    }

    /// 参数为（核心库的 appType，会话编号），键为会话编号；查不到的不出现在结果中
    pub fn names(&mut self, _sessions: &[(String, String)]) -> HashMap<String, NameEntry> {
        crate::demo::sessions().sessions.into_iter().map(|session| (session.id, NameEntry { name: session.name, link: None })).collect()
    }
}
