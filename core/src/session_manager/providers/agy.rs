//! 移植自 cc-switch（MIT）的 src-tauri/src/session_manager/providers/agy.rs，只保留用量统计用到的部分。

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::Value;

use super::utils::{for_each_jsonl_value, parse_timestamp_to_ms};

/// Antigravity CLI keeps sessions in `~/.gemini/antigravity-cli/brain`, while the desktop app
/// writes the same layout to `~/.gemini/antigravity/brain`, the standalone IDE writes to
/// `~/.gemini/antigravity-ide/brain`, and standalone ACP runs write to
/// `~/.gemini/antigravity-acp/brain`. API-key providers run agy with a private `--gemini_dir`
/// (`~/.cc-switch/agy/<provider>/`), so their sessions live under that directory's
/// `antigravity-cli/brain`. T3 Code runs `antigravity-acp` with an isolated `GEMINI_HOME` per
/// instance (`~/.t3/userdata/providers/antigravity/<instance>/antigravity-acp/brain`, or under
/// `$T3CODE_HOME`). Orca gives every chat its own app data directory
/// (`<Orca user data>/agy-sessions/<hash>/brain`). All of them are scanned.
pub fn session_roots() -> Vec<PathBuf> {
    session_roots_for(
        crate::agy_config::agy_dir(),
        &crate::agy_config::key_profiles_root(),
        &t3_code_homes(),
        &orca_slot_roots(),
    )
}

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    let raw = std::env::var_os(key)?;
    match raw.to_str() {
        Some(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
        }
        None => (!raw.is_empty()).then(|| PathBuf::from(raw)),
    }
}

fn t3_code_homes() -> Vec<PathBuf> {
    // Avoid leaking an ambient T3CODE_HOME into tests that isolate home via CC_SWITCH_TEST_HOME.
    let env_home = if non_empty_env_path("CC_SWITCH_TEST_HOME").is_some() {
        None
    } else {
        non_empty_env_path("T3CODE_HOME")
    };
    collect_t3_code_homes(&crate::config::get_home_dir(), env_home)
}

fn collect_t3_code_homes(home_dir: &Path, env_home: Option<PathBuf>) -> Vec<PathBuf> {
    let mut homes = Vec::new();
    let mut seen_canonical = HashSet::new();
    for candidate in env_home
        .into_iter()
        .chain(std::iter::once(home_dir.join(".t3")))
    {
        if homes.contains(&candidate) {
            continue;
        }
        if let Ok(canonical) = candidate.canonicalize() {
            if !seen_canonical.insert(canonical) {
                continue;
            }
        }
        homes.push(candidate);
    }
    homes
}

/// Where Orca keeps its per-chat slots: `agy-sessions` in its Electron user data directory, or
/// `~/.gemini/sessions` when that is on another Windows drive than `~/.gemini`.
fn orca_slot_roots() -> Vec<PathBuf> {
    // Tests stay under their own home even when these variables are set.
    let env = match (crate::config::test_home_override(), std::env::consts::OS) {
        (Some(_), _) => None,
        (None, "windows") => non_empty_env_path("APPDATA"),
        (None, "macos") => None,
        (None, _) => non_empty_env_path("XDG_CONFIG_HOME"),
    };
    let home = crate::config::get_home_dir();
    vec![
        electron_data_root(&home, std::env::consts::OS, env)
            .join("orca")
            .join("agy-sessions"),
        home.join(".gemini").join("sessions"),
    ]
}

/// The parent of an Electron app's user data directory. `env` is `%APPDATA%` or
/// `$XDG_CONFIG_HOME`; the latter counts only when absolute, as the XDG specification requires.
fn electron_data_root(home: &Path, os: &str, env: Option<PathBuf>) -> PathBuf {
    match (os, env) {
        ("macos", _) => home.join("Library").join("Application Support"),
        ("windows", None) => home.join("AppData").join("Roaming"),
        ("windows", Some(path)) => path,
        (_, Some(path)) if path.is_absolute() => path,
        _ => home.join(".config"),
    }
}

/// Orca names a slot after the first 32 hex digits of the chat id's SHA-256.
fn is_orca_slot(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn sorted_subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    dirs
}

fn session_roots_for(
    cli: PathBuf,
    key_profiles_root: &Path,
    t3_homes: &[PathBuf],
    orca_slot_roots: &[PathBuf],
) -> Vec<PathBuf> {
    // Orca moves an older conversation into its chat's slot when it is resumed and continues it
    // there. The original can stay behind if it was in use, so the slot has to win.
    let mut roots: Vec<PathBuf> = orca_slot_roots
        .iter()
        .flat_map(|root| sorted_subdirs(root))
        .filter(|slot| is_orca_slot(slot))
        .map(|slot| slot.join("brain"))
        .collect();
    roots.push(cli.join("brain"));
    for sibling in ["antigravity", "antigravity-ide", "antigravity-acp"] {
        roots.push(cli.with_file_name(sibling).join("brain"));
    }
    for dir in sorted_subdirs(key_profiles_root) {
        roots.push(dir.join("antigravity-cli").join("brain"));
    }
    for t3_home in t3_homes {
        for state_dir in ["userdata", "dev"] {
            let instances_root = t3_home
                .join(state_dir)
                .join("providers")
                .join("antigravity");
            for instance_dir in sorted_subdirs(&instances_root) {
                roots.push(instance_dir.join("antigravity-acp").join("brain"));
            }
        }
    }
    roots
}

pub(crate) fn records(path: &Path) -> Result<Vec<Value>, String> {
    // The export can rewrite steps as they finish. The latest record for a step wins.
    let mut steps = BTreeMap::new();
    for_each_jsonl_value(path, |value| {
        if let Some(index) = value["step_index"].as_u64() {
            steps.insert(index, value);
        }
        Ok(())
    })
    .map_err(|e| format!("Cannot read Antigravity transcript: {e}"))?;
    Ok(steps.into_values().collect())
}

/// Every readable `transcript_full.jsonl` across CLI, IDE, ACP, T3 Code, Orca, and API-key roots,
/// including `/btw` side questions and `/boost` subagent runs.
pub(crate) fn transcript_files() -> Vec<(String, PathBuf)> {
    transcript_files_in_roots(&session_roots())
}

/// Session usage can survive in a conversation database after the transcript is absent.
pub(crate) fn native_usage_files() -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();
    for root in session_roots() {
        let Some(base) = root.parent().and_then(|base| base.canonicalize().ok()) else {
            continue;
        };
        let conversations = base.join("conversations");
        for entry in fs::read_dir(&conversations).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "db") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|id| id.to_str())
                .filter(|id| valid_session_id(id))
            else {
                continue;
            };
            if let Some(path) = db_file(&conversations, Some(&base), id) {
                files.push((id.to_owned(), path));
            }
        }
    }
    files
}

pub(crate) fn transcript_files_in_roots(roots: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for root in roots {
        let canonical_root = root.canonicalize().ok();
        for (id, path) in transcript_files_in_root(root, canonical_root.as_deref()) {
            if seen.insert(id.clone()) {
                files.push((id, path));
            }
        }
    }
    files
}

fn transcript_files_in_root(root: &Path, canonical_root: Option<&Path>) -> Vec<(String, PathBuf)> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| {
            let id = entry
                .file_name()
                .into_string()
                .ok()
                .filter(|id| valid_session_id(id))?;
            Some((id.clone(), valid_transcript(root, canonical_root, &id)?))
        })
        .collect()
}

fn valid_transcript(root: &Path, canonical_root: Option<&Path>, id: &str) -> Option<PathBuf> {
    let path = root
        .join(id)
        .join(".system_generated/logs/transcript_full.jsonl");
    (path.is_file()
        && path
            .canonicalize()
            .ok()
            .zip(canonical_root)
            .is_some_and(|(path, root)| path.starts_with(root)))
    .then_some(path)
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn wal_sibling_path(path: &Path) -> PathBuf {
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    PathBuf::from(wal)
}

fn has_nonempty_wal(path: &Path) -> bool {
    let wal_nonempty = |db: &Path| match fs::metadata(wal_sibling_path(db)) {
        Ok(meta) => meta.len() > 0,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    };
    if wal_nonempty(path) {
        return true;
    }
    path.canonicalize()
        .ok()
        .filter(|canonical| canonical != path)
        .is_some_and(|canonical| wal_nonempty(&canonical))
}

pub(crate) fn open_db(path: &Path) -> Option<rusqlite::Connection> {
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    match crate::database::open_foreign(path) {
        Ok(conn) => {
            let _ = conn.busy_timeout(Duration::ZERO);
            let probe = conn.prepare("SELECT 1 FROM sqlite_master LIMIT 1").err();
            match probe {
                None => return Some(conn),
                Some(rusqlite::Error::SqliteFailure(err, _))
                    if err.code == rusqlite::ErrorCode::CannotOpen => {}
                Some(_) => return None,
            }
        }
        Err(rusqlite::Error::SqliteFailure(err, _))
            if err.code == rusqlite::ErrorCode::CannotOpen && path.is_file() => {}
        Err(_) => return None,
    }
    open_db_immutable(path, flags)
}

/// Fallback for checkpointed WAL databases without a `-shm` sibling that fail in
/// `SQLITE_OPEN_READ_ONLY` with `SQLITE_CANTOPEN` (14). Refuses to open when a non-empty `-wal`
/// file exists, because `immutable=1` would silently ignore uncheckpointed rows in `-wal`.
fn open_db_immutable(path: &Path, flags: rusqlite::OpenFlags) -> Option<rusqlite::Connection> {
    if has_nonempty_wal(path) {
        return None;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let conn = rusqlite::Connection::open_with_flags(
        crate::database::sqlite_uri(&abs, "immutable=1"),
        flags | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .ok()?;
    conn.busy_timeout(Duration::ZERO).ok()?;
    conn.prepare("SELECT 1 FROM sqlite_master LIMIT 1").ok()?;
    Some(conn)
}

/// Returns the canonicalized path of `conversations/<id>.db` when it exists inside `canonical_base`.
/// Returning the canonical path keeps `TRAJECTORY_CACHE` keys aligned with `delete_session`.
fn db_file(conv_dir: &Path, canonical_base: Option<&Path>, id: &str) -> Option<PathBuf> {
    let path = conv_dir.join(format!("{id}.db"));
    if !path.is_file() {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    canonical_base
        .is_none_or(|base| canonical.starts_with(base))
        .then_some(canonical)
}

/// agy 把模型切换写进会话正文：`changed setting \`Model Selection\` from X to Y`。
/// 逐条响应本身通常没有模型字段，按 step 顺序继承最近一次切换即可还原当时的模型。
pub(crate) fn model_from_settings_change(content: &str) -> Option<String> {
    let start = content.find("Model Selection")?;
    let rest = &content[start..];
    let to = rest.find(" to ")? + 4;
    let tail = &rest[to..];
    // 模型名里本身有点（Gemini 3.8），只把「句号 + 空格」当成句子结束。
    let end = tail
        .find(". ")
        .or_else(|| tail.find('\n'))
        .or_else(|| tail.find('`'))
        .unwrap_or(tail.len());
    let model = tail[..end].trim().trim_matches('.').trim();
    if model.is_empty() || model.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(model.to_string())
    }
}

pub(crate) fn timestamp(value: &Value) -> Option<i64> {
    parse_timestamp_to_ms(&value["created_at"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write_jsonl(path: &Path, lines: &[Value]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let raw: String = lines.iter().map(|v| format!("{v}\n")).collect();
        fs::write(path, raw).unwrap();
    }

    #[test]
    fn orca_data_follows_the_platform() {
        let home = tempfile::tempdir().unwrap();
        let (home, other) = (home.path(), home.path().join("elsewhere"));
        for (os, env, expected) in [
            ("macos", None, home.join("Library/Application Support")),
            ("windows", None, home.join("AppData/Roaming")),
            ("windows", Some(other.clone()), other.clone()),
            ("linux", None, home.join(".config")),
            ("linux", Some(other.clone()), other.clone()),
            ("linux", Some("relative".into()), home.join(".config")),
        ] {
            assert_eq!(electron_data_root(home, os, env), expected, "{os}");
        }
    }

    #[test]
    fn agy_skips_immutable_fallback_when_nonempty_wal_exists_without_shm() {
        let dir = tempfile::tempdir().unwrap();
        let live_dir = dir.path().join("live");
        let crash_dir = dir.path().join("crash");
        fs::create_dir_all(&live_dir).unwrap();
        fs::create_dir_all(crash_dir.join("conversations")).unwrap();

        let live_db = live_dir.join("conversation_summaries.db");
        {
            let conn = rusqlite::Connection::open(&live_db).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
                .unwrap();
            conn.execute_batch(
                "PRAGMA wal_autocheckpoint=0;
                 CREATE TABLE conversation_summaries(
                     conversation_id TEXT,
                     title TEXT,
                     workspace_uris TEXT,
                     preview TEXT,
                     last_modified_time TEXT,
                     step_count INTEGER,
                     nesting_depth INTEGER,
                     agent_name TEXT
                 );
                 INSERT INTO conversation_summaries VALUES
                     ('persisted-1', 'Persisted Title', '[]', 'hi', '2026-11-08T01:00:00Z', 2, 0, '');
                 PRAGMA wal_checkpoint(TRUNCATE);
                 INSERT INTO conversation_summaries VALUES
                     ('wal-only-2', 'WAL Only Title', '[]', 'wal', '2026-11-08T01:05:00Z', 3, 0, '');",
            )
            .unwrap();
            let live_wal = wal_sibling_path(&live_db);
            assert!(
                fs::metadata(&live_wal).unwrap().len() > 0,
                "expected uncheckpointed rows in -wal"
            );
            // Copy .db + non-empty -wal without -shm to simulate an abnormal crash.
            fs::copy(&live_db, crash_dir.join("conversation_summaries.db")).unwrap();
            fs::copy(&live_wal, crash_dir.join("conversation_summaries.db-wal")).unwrap();
        }

        let crash_summaries = crash_dir.join("conversation_summaries.db");
        let ro_flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;

        // Cross-platform check: immutable fallback refuses non-empty -wal.
        assert!(has_nonempty_wal(&crash_summaries));
        assert!(open_db_immutable(&crash_summaries, ro_flags).is_none());

        // Non-empty -wal without -shm on conversations/<id>.db as well.
        let live_conv = live_dir.join("side-wal.db");
        let crash_conv = crash_dir.join("conversations/side-wal.db");
        {
            let conn = rusqlite::Connection::open(&live_conv).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
                .unwrap();
            conn.execute_batch(
                "PRAGMA wal_autocheckpoint=0;
                 CREATE TABLE trajectory_meta(trajectory_id TEXT, trajectory_type INTEGER);
                 PRAGMA wal_checkpoint(TRUNCATE);
                 INSERT INTO trajectory_meta VALUES ('side-wal', 22);",
            )
            .unwrap();
            let live_wal = wal_sibling_path(&live_conv);
            assert!(fs::metadata(&live_wal).unwrap().len() > 0);
            fs::copy(&live_conv, &crash_conv).unwrap();
            fs::copy(&live_wal, wal_sibling_path(&crash_conv)).unwrap();
        }
        assert!(open_db_immutable(&crash_conv, ro_flags).is_none());

        // End-to-end check on Unix (non-root): a read-only directory prevents SQLite from
        // creating `-shm` in `SQLITE_OPEN_READ_ONLY`, forcing `SQLITE_CANTOPEN` -> immutable
        // fallback. With a non-empty `-wal`, `open_db` must return `None`.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            struct RestorePerms(Vec<PathBuf>);
            impl Drop for RestorePerms {
                fn drop(&mut self) {
                    for p in &self.0 {
                        let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o755));
                    }
                }
            }

            let conv_dir = crash_dir.join("conversations");
            let _guard = RestorePerms(vec![crash_dir.clone(), conv_dir.clone()]);
            fs::set_permissions(&crash_dir, fs::Permissions::from_mode(0o555)).unwrap();
            fs::set_permissions(&conv_dir, fs::Permissions::from_mode(0o555)).unwrap();

            // Skip only if running as root where mode 0555 still allows file creation.
            let dir_is_enforced_ro = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(crash_dir.join(".perm_probe"))
                .is_err();
            if dir_is_enforced_ro {
                // Confirm the initial read-only probe actually hits SQLITE_CANTOPEN so
                // `open_db` must rely on `open_db_immutable`'s `-wal` guard.
                let probe_err = rusqlite::Connection::open_with_flags(&crash_summaries, ro_flags)
                    .and_then(|c| c.prepare("SELECT 1 FROM sqlite_master LIMIT 1").map(|_| ()))
                    .unwrap_err();
                assert!(
                    matches!(
                        probe_err,
                        rusqlite::Error::SqliteFailure(err, _)
                            if err.code == rusqlite::ErrorCode::CannotOpen
                    ),
                    "expected SQLITE_CANTOPEN on WAL DB without -shm in read-only dir, got {probe_err:?}"
                );
                assert!(open_db(&crash_summaries).is_none());
                let canon_conv = crash_conv.canonicalize().unwrap();
                assert!(open_db(&canon_conv).is_none());

                // Truncate -wal to 0 bytes (still no -shm, still read-only dir):
                // immutable=1 fallback must now succeed and read the checkpointed DB.
                fs::set_permissions(&crash_dir, fs::Permissions::from_mode(0o755)).unwrap();
                fs::write(crash_dir.join("conversation_summaries.db-wal"), b"").unwrap();
                fs::set_permissions(&crash_dir, fs::Permissions::from_mode(0o555)).unwrap();

                assert!(open_db(&crash_summaries).is_some());
            }
        }

        // Cross-platform check: 0-byte -wal allows immutable=1 fallback and reads persisted row.
        fs::write(crash_dir.join("conversation_summaries.db-wal"), b"").unwrap();
        assert!(!has_nonempty_wal(&crash_summaries));
        let conn = open_db_immutable(&crash_summaries, ro_flags).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM conversation_summaries", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(count, 1);
        drop(conn);

        // Corrupt file must also fail open_db_immutable's sqlite_master probe.
        let bad_db = crash_dir.join("corrupt.db");
        fs::write(&bad_db, b"not sqlite").unwrap();
        assert!(open_db_immutable(&bad_db, ro_flags).is_none());
    }

    #[test]
    fn agy_discovers_t3_code_and_standalone_acp_roots_deduplicating_t3_home_and_skipping_symlinks()
    {
        let home = tempfile::tempdir().unwrap();
        let default_t3 = home.path().join(".t3");
        let custom_t3 = home.path().join("custom-t3");
        let key_profiles = home.path().join(".cc-switch/agy");
        let key_profile = key_profiles.join("relay");
        let userdata_inst_b = default_t3.join("userdata/providers/antigravity/inst-b");
        let userdata_inst_a = default_t3.join("userdata/providers/antigravity/inst-a");
        let dev_inst = custom_t3.join("dev/providers/antigravity/dev-inst");
        for dir in [&key_profile, &userdata_inst_b, &userdata_inst_a, &dev_inst] {
            fs::create_dir_all(dir).unwrap();
        }
        // Non-directory entries and symlinked instance directories must be skipped.
        fs::write(
            default_t3.join("userdata/providers/antigravity/not-a-dir"),
            b"",
        )
        .unwrap();
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(
                outside.path(),
                default_t3.join("userdata/providers/antigravity/symlink-inst"),
            )
            .unwrap();
            let t3_link = home.path().join("t3-link");
            std::os::unix::fs::symlink(&default_t3, &t3_link).unwrap();
            assert_eq!(
                collect_t3_code_homes(home.path(), Some(t3_link)),
                vec![home.path().join("t3-link")]
            );
        }

        assert_eq!(
            collect_t3_code_homes(home.path(), Some(default_t3.clone())),
            vec![default_t3.clone()]
        );
        let t3_homes = collect_t3_code_homes(home.path(), Some(custom_t3.clone()));
        assert_eq!(t3_homes, vec![custom_t3.clone(), default_t3.clone()]);

        let cli = home.path().join(".gemini/antigravity-cli");
        assert_eq!(
            session_roots_for(cli.clone(), &key_profiles, &t3_homes, &[]),
            vec![
                cli.join("brain"),
                home.path().join(".gemini/antigravity/brain"),
                home.path().join(".gemini/antigravity-ide/brain"),
                home.path().join(".gemini/antigravity-acp/brain"),
                key_profile.join("antigravity-cli/brain"),
                dev_inst.join("antigravity-acp/brain"),
                userdata_inst_a.join("antigravity-acp/brain"),
                userdata_inst_b.join("antigravity-acp/brain"),
            ]
        );
    }

    #[test]
    #[serial_test::serial]
    fn agy_lists_orca_slots_once_and_prefers_them_over_a_left_behind_original() {
        let home = crate::test_support::TestHome::new();
        let [slots, fallback] = <[PathBuf; 2]>::try_from(orca_slot_roots()).unwrap();
        assert!(slots.starts_with(home.path()) && slots.ends_with("orca/agy-sessions"));
        let log = ".system_generated/logs/transcript_full.jsonl";
        let prompt = |text: &str| json!({"step_index": 0, "type": "USER_INPUT", "content": text});
        let slot = slots.join("0123456789abcdef0123456789abcdef");
        let moved = slot.join("brain/moved").join(log);
        write_jsonl(&moved, &[prompt("continued in Orca")]);
        let cli = home.path().join(".gemini/antigravity-cli/brain");
        write_jsonl(&cli.join("moved").join(log), &[prompt("original")]);
        write_jsonl(&cli.join("cli-only").join(log), &[prompt("cli")]);
        write_jsonl(
            &fallback
                .join("fedcba9876543210fedcba9876543210/brain/other-drive")
                .join(log),
            &[prompt("other drive")],
        );
        // Not an Orca slot name.
        write_jsonl(
            &fallback.join("notes/brain/unrelated").join(log),
            &[prompt("unrelated")],
        );

        let mut files = transcript_files();
        files.sort();
        let ids: Vec<_> = files.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["cli-only", "moved", "other-drive"]);
        assert_eq!(files[1].1, moved);
    }
}
