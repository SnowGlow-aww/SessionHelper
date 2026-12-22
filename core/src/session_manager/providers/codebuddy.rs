//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/codebuddy.rs，只保留用量统计用到的部分。

use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn projects_dir() -> PathBuf {
    crate::codebuddy_config::data_dir().join("projects")
}

/// Top-level `*.jsonl` transcripts of every project directory. Same-named
/// sub-directories only hold sidecar files (`tool-results`).
pub(crate) fn session_files(projects: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(projects) = fs::read_dir(projects) else {
        return files;
    };
    for project in projects.flatten() {
        let Ok(entries) = fs::read_dir(project.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") && path.is_file() {
                files.push(path);
            }
        }
    }
    files
}
