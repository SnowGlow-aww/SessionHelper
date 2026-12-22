use super::super::tests::{append, modified, row, write, Place};
use super::*;
use serde_json::json;

fn source(place: &Place) -> SessionNames {
    SessionNames::with(place.join("claude"), vec![place.join("desktop"), place.join("other")], place.join("codex"), antigravity::data_folders(&place.join("gemini")))
}

fn ask(names: &mut SessionNames, sessions: &[(&str, &str)]) -> Vec<(String, String, Option<String>)> {
    let sessions: Vec<_> = sessions.iter().map(|(app, id)| (app.to_string(), id.to_string())).collect();
    let mut found: Vec<_> = names.names(&sessions).into_iter().map(|(id, entry)| (id, entry.name, entry.link)).collect();
    found.sort();
    found
}

fn entry(id: &str, name: &str, link: Option<&str>) -> (String, String, Option<String>) {
    (id.into(), name.into(), link.map(str::to_string))
}

#[test]
fn claude_code() {
    let place = Place::new();
    let record = |desktop: &str, name: &str, value| write(&place.join(format!("{desktop}/claude-code-sessions/a/b/{name}.json")), row(value));
    record("desktop", "local_1", json!({ "cliSessionId": "s1", "title": "甲" }));
    record("desktop", "local_2", json!({ "cliSessionId": "s2", "title": "乙", "sshConfig": { "host": "demo" } }));
    record("desktop", "local_3", json!({ "cliSessionId": "s3", "title": "" }));
    record("desktop", "remote_4", json!({ "cliSessionId": "s4", "title": "不是本机会话的记录" }));
    write(&place.join("claude/projects/-demo/s3/custom-title.json"), row(json!({ "customTitle": "改过的名称" })));
    let mut names = source(&place);
    let wanted = [("claude", "s1"), ("claude", "s2"), ("claude", "s3"), ("claude", "s4"), ("codex", "s1")];
    assert_eq!(ask(&mut names, &wanted), [entry("s1", "甲", Some("claude://claude.ai/epitaxy/local_1")), entry("s3", "改过的名称", None)], "不在本机的与没有名称的不列出；终端会话取自改名时另存的文件");
    // 改名后更新；另一数据目录中有较新的一份时以其为准
    record("desktop", "local_1", json!({ "cliSessionId": "s1", "title": "改名" }));
    assert_eq!(ask(&mut names, &wanted[..1])[0].1, "改名");
    record("other", "local_9", json!({ "cliSessionId": "s1", "title": "另一处" }));
    modified(&place.join("other/claude-code-sessions/a/b/local_9.json"), 5.0);
    assert_eq!(ask(&mut names, &wanted[..1]), [entry("s1", "另一处", Some("claude://claude.ai/epitaxy/local_9"))]);
    write(&place.join("claude/projects/-demo/s3/custom-title.json"), row(json!({ "customTitle": "再次改名" })));
    assert_eq!(ask(&mut names, &wanted[2..3])[0].1, "再次改名");
}

#[test]
fn codex_and_antigravity() {
    let place = Place::new();
    let mut names = source(&place);
    let wanted = [("codex", "t1"), ("agy", "c1"), ("agy", "c2")];
    assert!(ask(&mut names, &wanted).is_empty());
    let index = place.join("codex/session_index.jsonl");
    write(&index, row(json!({ "id": "t1", "thread_name": "旧名" })) + &row(json!({ "id": "t2", "thread_name": "别的" })));
    assert_eq!(ask(&mut names, &wanted[..1]), [entry("t1", "旧名", Some("codex://threads/t1"))]);
    append(&index, &row(json!({ "id": "t1", "thread_name": "新名" })));
    let database = place.join("gemini/antigravity/conversation_summaries.db");
    std::fs::create_dir_all(database.parent().unwrap()).unwrap();
    let writer = rusqlite::Connection::open(&database).unwrap();
    writer.execute_batch("CREATE TABLE conversation_summaries (conversation_id text, title text); INSERT INTO conversation_summaries VALUES ('c1', '图表 \n第二行'), ('c2', ''), ('c3', '别的')").unwrap();
    assert_eq!(ask(&mut names, &wanted), [entry("c1", "图表", None), entry("t1", "新名", Some("codex://threads/t1"))]);
    writer.execute_batch("UPDATE conversation_summaries SET title = '乙' WHERE conversation_id = 'c2'").unwrap();
    assert_eq!(ask(&mut names, &wanted[2..]), [entry("c2", "乙", None)]);
}
