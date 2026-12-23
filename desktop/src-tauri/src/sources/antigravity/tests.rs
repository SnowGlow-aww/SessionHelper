use super::super::sqlite::Reader;
use super::super::tests::*;
use super::*;
use crate::sys::demo::Machine;
use rusqlite::Connection;
use std::fs;

const AGY: u32 = 500;

/// 在临时文件夹中搭出对话数据库，由虚构的进程持有
struct World {
    place: Place,
    machine: Arc<Machine>,
    source: AntigravitySource,
}

impl World {
    /// 所属进程已运行十秒
    fn new() -> Self {
        let (place, machine) = (Place::new(), Machine::new());
        machine.add(process(AGY, None, "agy", 10));
        let world = World { source: AntigravitySource::with(machine.clone(), place.join("gemini")), place, machine };
        (1..10).for_each(|n| write(&world.lock(n), ""));
        world.summaries(
            "CREATE TABLE conversation_summaries (conversation_id text, title text, preview text, step_count integer, last_modified_time datetime, workspace_uris text, status text, agent_name text,
             parent_conversation_id text, nesting_depth integer, not_fully_idle numeric, killed numeric, raw_summary blob, PRIMARY KEY (conversation_id));",
        );
        world
    }

    fn home(&self) -> PathBuf {
        self.place.join("gemini/antigravity-cli")
    }

    fn path(&self, n: u32) -> PathBuf {
        database(&self.home(), &id(n))
    }

    fn lock(&self, n: u32) -> PathBuf {
        self.home().join("presence").join(format!("{}.lock", id(n)))
    }

    fn create(&self, n: u32) {
        create(&self.path(n), None, "", 4);
    }

    fn child(&self, n: u32, parent: u32, role: &str) {
        create(&self.path(n), Some(parent), role, 4);
    }

    fn change(&self, n: u32, sql: impl AsRef<str>) {
        execute(&self.path(n), sql.as_ref());
    }

    fn summaries(&self, sql: &str) {
        execute(&self.home().join("conversation_summaries.db"), sql);
    }

    fn summary(&self, summary: About) {
        let About { n, title, preview, steps, status, parent, unsettled, killed } = summary;
        let stamp = chrono::Utc::now() + chrono::Duration::seconds(60);
        self.summaries(&format!(
            "INSERT OR REPLACE INTO conversation_summaries VALUES ('{}', '{title}', '{preview}', {steps}, '{}', '[\"file:///demo/space\"]', 'CASCADE_RUN_STATUS_{status}', '{}', '{}', 0, {unsettled}, {killed}, NULL);",
            id(n),
            stamp.format("%Y-%m-%d %H:%M:%S%.6f+00:00"),
            if parent.is_some() { "self" } else { "" },
            parent.map(id).unwrap_or_default(),
        ));
    }

    fn hold(&self, files: &[PathBuf]) {
        self.machine.hold(AGY, files);
    }

    fn all(&mut self) -> Vec<Session> {
        scan(&mut self.source, &self.machine, now())
    }

    fn find(&mut self, n: u32) -> Option<Session> {
        self.all().into_iter().find(|session| session.id == id(n))
    }

    fn state(&mut self, n: u32) -> Activity {
        self.find(n).unwrap().state
    }

    fn model(&mut self, n: u32) -> (Option<String>, Option<String>) {
        let used = self.find(n).unwrap().usage;
        (used.model, used.effort)
    }
}

struct About {
    n: u32,
    title: &'static str,
    preview: &'static str,
    steps: i64,
    status: &'static str,
    parent: Option<u32>,
    unsettled: u8,
    killed: u8,
}

const fn about(n: u32) -> About {
    About { n, title: "", preview: "", steps: 0, status: "IDLE", parent: None, unsettled: 0, killed: 0 }
}

fn id(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

fn some(model: &str, effort: &str) -> (Option<String>, Option<String>) {
    (Some(model.into()), Some(effort.into()))
}

fn execute(path: &Path, sql: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    Connection::open(path).unwrap().execute_batch(sql).unwrap();
}

// protobuf 编码；字段编号与程序内嵌的定义一致
fn varint(mut value: u64) -> Vec<u8> {
    let mut out = vec![];
    while value > 127 {
        out.push(value as u8 & 127 | 128);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn number(field: u64, value: u64) -> Vec<u8> {
    [varint(field << 3), varint(value)].concat()
}

fn bytes(field: u64, value: impl AsRef<[u8]>) -> Vec<u8> {
    [varint(field << 3 | 2), varint(value.as_ref().len() as u64), value.as_ref().to_vec()].concat()
}

fn hex(bytes: &[u8]) -> String {
    format!("x'{}'", bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
}

/// 相对现在的秒数
fn time(offset: i64) -> Vec<u8> {
    number(1, (now() / 1000 + offset) as u64)
}

fn planner(model: u64, name: &str) -> Vec<u8> {
    [number(1, model), bytes(28, name)].concat()
}

const SCHEMA: &str = "
    CREATE TABLE trajectory_meta (trajectory_id text, cascade_id text, trajectory_type integer, source integer, PRIMARY KEY (trajectory_id));
    CREATE TABLE steps (idx integer, step_type integer, status integer, has_subtrajectory numeric, metadata blob, error_details blob, permissions blob, task_details blob, render_info blob, step_payload blob, step_format integer, PRIMARY KEY (idx));
    CREATE TABLE gen_metadata (idx integer, data blob, size integer, PRIMARY KEY (idx));
    CREATE TABLE executor_metadata (idx integer, data blob, PRIMARY KEY (idx));
    CREATE TABLE trajectory_metadata_blob (id text, data blob, PRIMARY KEY (id));";

fn create(path: &Path, parent: Option<u32>, role: &str, kind: u32) {
    let mut record = [bytes(2, time(-1)), bytes(7, "file:///demo/%E5%B7%A5%E4%BD%9C%20a")].concat();
    if let Some(parent) = parent {
        record.extend([bytes(5, id(parent)), bytes(8, [bytes(1, "self"), bytes(2, role), number(7, 1532)].concat())].concat());
    }
    execute(path, &format!("{SCHEMA} INSERT INTO trajectory_meta VALUES ('t', 'c', {kind}, 17); INSERT INTO trajectory_metadata_blob VALUES ('main', {});", hex(&record)));
}

/// 一个步骤。kind：14 提问，15 回复，17 错误，132 工具，138 提问用户；status：2 执行中，3 完成，6 已取消，8 生成中，9 等待用户
#[derive(Default)]
struct Step {
    index: i64,
    kind: i64,
    status: i64,
    model: Option<u64>,
    /// 相对现在的秒数
    offset: i64,
    moved: bool,
    requested: Option<u64>,
}

fn step(index: i64, kind: i64, status: i64) -> Step {
    Step { index, kind, status, ..Step::default() }
}

impl Step {
    fn sql(self) -> String {
        let model = self.model.map(|model| number(11, model)).unwrap_or_default();
        let metadata = [bytes(1, time(self.offset)), bytes(8, time(self.offset)), model].concat();
        let task = if self.moved { hex(&[bytes(1, "task"), bytes(8, time(self.offset))].concat()) } else { "NULL".into() };
        let payload = self.requested.map_or("NULL".into(), |model| hex(&bytes(19, bytes(12, bytes(1, number(1, model))))));
        format!("INSERT OR REPLACE INTO steps VALUES ({}, {}, {}, 0, {}, NULL, NULL, {task}, NULL, {payload}, 0);", self.index, self.kind, self.status, hex(&metadata))
    }
}

fn execution(index: i64, last: u64, reason: u64, config: Option<Vec<u8>>) -> String {
    let config = config.map(|config| bytes(10, bytes(1, config))).unwrap_or_default();
    format!("INSERT INTO executor_metadata VALUES ({index}, {});", hex(&[number(1, reason), number(3, last), config].concat()))
}

fn neon() -> Option<Vec<u8>> {
    Some(planner(1532, "gemini-4-neon-high"))
}

#[test]
fn turns_and_models() {
    let mut world = World::new();
    world.create(1);
    world.hold(&[world.lock(1)]);
    let found = world.find(1).unwrap();
    assert_eq!((found.state, found.name.as_str(), found.openable), (Activity::Idle, "工作 a", false), "新对话为空闲，名称取自文件夹");
    world.change(1, Step { requested: Some(1532), ..step(0, 14, 3) }.sql());
    assert_eq!(world.state(1), Activity::Busy, "提问之后运行中");
    assert_eq!(world.model(1), (None, None), "尚不知道编号对应的模型");
    world.change(1, Step { model: Some(1532), ..step(1, 15, 8) }.sql());
    // 生成记录中，全部上下文排在配置之前
    let record = [bytes(1, bytes(1, "x".repeat(200_000))), bytes(3, planner(1532, "gemini-4-neon-high"))].concat();
    world.change(1, format!("INSERT INTO gen_metadata VALUES (0, {}, 0);", hex(&record)));
    assert_eq!(world.model(1), some("gemini-4-neon", "high"), "模型与 effort 取自生成记录");
    world.change(1, Step { model: Some(1532), ..step(1, 15, 3) }.sql() + &step(2, 132, 9).sql());
    let found = world.find(1).unwrap();
    assert_eq!((found.state, found.reason), (Activity::Waiting, Some(WaitReason::Permission)), "等待批准");
    world.change(1, step(2, 138, 9).sql());
    assert_eq!(world.find(1).unwrap().reason, Some(WaitReason::Question), "向用户提问");
    world.change(1, step(2, 132, 3).sql() + &Step { model: Some(1532), ..step(3, 15, 3) }.sql() + &execution(0, 3, 4, None));
    assert_eq!(world.state(1), Activity::Idle, "一轮结束后为空闲");
    world.change(1, step(4, 14, 3).sql() + &step(5, 132, 6).sql() + &execution(1, 5, 2, None));
    assert_eq!(world.state(1), Activity::Idle, "由用户中止");
    world.change(1, step(6, 14, 3).sql() + &step(7, 15, 3).sql() + &step(8, 17, 3).sql() + &execution(2, 7, 1, None));
    assert_eq!(world.state(1), Activity::Idle, "以错误结束");
    world.change(1, Step { requested: Some(1533), ..step(9, 14, 3) }.sql() + &execution(3, 8, 4, neon()));
    world.summary(About { steps: 9, ..about(1) });
    assert_eq!(world.state(1), Activity::Busy, "摘要尚未更新时以步骤为准");
    world.summary(About { title: "图表配色", preview: "<USER_REQUEST>\n正文\n</USER_REQUEST>", steps: 10, ..about(1) });
    let found = world.find(1).unwrap();
    assert_eq!((found.state, found.name.as_str()), (Activity::Idle, "图表配色"), "摘要已涵盖全部步骤且为空闲");
    world.summary(About { preview: "<USER_REQUEST>\n正文\n</USER_REQUEST>", steps: 10, ..about(1) });
    assert_eq!(world.find(1).unwrap().name, "正文", "没有标题时取首条消息");
    world.summary(About { steps: 10, ..about(1) });
    assert_eq!(world.find(1).unwrap().name, "space");
    world.machine.end(AGY);
    assert!(world.all().is_empty(), "进程退出后对话不再显示");
}

#[test]
fn models_known_from_other_conversations() {
    let mut world = World::new();
    world.create(1);
    world.change(1, step(0, 14, 3).sql() + &execution(0, 0, 4, neon()));
    world.create(2);
    world.change(2, Step { requested: Some(1532), ..step(0, 14, 3) }.sql());
    world.hold(&[world.lock(2)]);
    assert_eq!(world.model(2), some("gemini-4-neon", "high"), "编号对应的模型取自其他对话");
    // 名称中没有 effort 时，取启动参数中的
    world.change(1, execution(1, 0, 4, Some(planner(1533, "gemini-pro-orchestrator"))));
    world.change(2, Step { requested: Some(1533), ..step(0, 14, 3) }.sql());
    let started = with_arguments(process(AGY, None, "agy", 10), &["agy", "--effort", "Low"]);
    world.machine.end(AGY);
    world.machine.add(started);
    world.hold(&[world.lock(2)]);
    assert_eq!(world.model(2), some("gemini-pro-orchestrator", "low"));
    assert_eq!(split_effort(Some("claude-opus-5-5-xhigh")), some("claude-opus-5-5", "xhigh"));
    assert_eq!((split_effort(Some("gemini-pro-orchestrator")).1, split_effort(Some("gemini")).0.as_deref(), split_effort(None)), (None, Some("gemini"), (None, None)));
}

#[test]
fn background_tasks() {
    let mut world = World::new();
    world.create(2);
    world.hold(&[world.lock(2)]);
    world.change(2, step(0, 14, 3).sql() + &step(1, 15, 3).sql() + &Step { moved: true, ..step(2, 132, 2) }.sql() + &step(3, 15, 3).sql() + &execution(0, 3, 4, None));
    let found = world.find(2).unwrap();
    assert_eq!((found.state, found.commands), (Activity::Background, 1), "回复结束后仍有后台命令");
    world.change(2, step(2, 132, 3).sql());
    assert_eq!(world.state(2), Activity::Idle, "后台命令结束");
    world.summary(About { steps: 4, unsettled: 1, ..about(2) });
    assert_eq!(world.state(2), Activity::Background, "摘要表明仍有后台任务");
    world.summary(About { steps: 3, unsettled: 1, ..about(2) });
    assert_eq!(world.state(2), Activity::Idle, "摘要落后于步骤时不采用");
}

#[test]
fn left_by_an_earlier_process() {
    let mut world = World::new();
    world.create(3);
    let old = |step: Step| Step { offset: -3600, ..step }.sql();
    world.change(3, old(step(0, 14, 3)) + &old(step(1, 132, 2)) + &old(step(2, 132, 9)));
    world.summary(About { steps: 3, status: "RUNNING", unsettled: 1, ..about(3) });
    world.hold(&[world.lock(3)]);
    assert_eq!(world.state(3), Activity::Idle, "上个进程遗留的步骤不算运行中");
    world.change(3, step(3, 14, 3).sql());
    assert_eq!(world.state(3), Activity::Busy, "其后的新一轮照常识别");
}

#[test]
fn agents() {
    let mut world = World::new();
    world.create(4);
    world.change(4, step(0, 14, 3).sql() + &step(1, 15, 3).sql() + &execution(0, 1, 4, neon()));
    world.child(20, 4, "核对链接");
    world.change(20, step(0, 101, 3).sql() + &Step { model: Some(1532), ..step(1, 15, 8) }.sql());
    world.child(21, 20, "下级");
    world.change(21, step(0, 101, 3).sql() + &Step { model: Some(1532), ..step(1, 15, 3) }.sql() + &execution(0, 1, 4, None));
    world.child(22, 4, "已终止");
    world.change(22, step(0, 101, 3).sql() + &step(1, 15, 8).sql());
    world.summary(About { steps: 2, unsettled: 1, ..about(4) });
    for (n, parent, killed) in [(20, 4, 0), (21, 20, 0), (22, 4, 1)] {
        world.summary(About { status: "RUNNING", parent: Some(parent), unsettled: 1, killed, ..about(n) });
    }
    world.hold(&[world.lock(4), world.path(20)]);
    let main = world.find(4).unwrap();
    assert_eq!((main.state, main.agents.iter().map(|agent| agent.title.as_str()).collect::<Vec<_>>()), (Activity::Background, vec!["核对链接"]), "只列出运行中的子代理，上级为后台运行");
    assert_eq!(usage(&main.agents[0].usage), (Some("gemini-4-neon"), Some("high")));
    world.change(21, step(2, 101, 3).sql());
    let main = world.find(4).unwrap();
    assert_eq!(main.agents.iter().map(|agent| (agent.depth, agent.parent.clone())).collect::<Vec<_>>(), [(0, None), (1, Some(id(20)))], "下级代理紧随上级");
    world.change(20, step(1, 15, 3).sql() + &execution(0, 1, 4, None));
    assert_eq!(world.find(4).unwrap().agents.iter().map(|agent| agent.id.clone()).collect::<Vec<_>>(), [id(20), id(21)], "等待下级的子代理继续保留");
    world.change(21, step(2, 132, 9).sql());
    assert_eq!(world.state(4), Activity::Waiting, "子代理等待批准时上级也算等待");
}

/// 对方正在写入：读取尚未并入的日志，不改动任何文件，也不受其阻塞
#[test]
fn databases_being_written() {
    let mut world = World::new();
    world.create(5);
    world.hold(&[world.lock(5)]);
    let path = world.path(5);
    let writer = Connection::open(&path).unwrap();
    writer.execute_batch(&format!("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0; {} {}", step(0, 14, 3).sql(), step(1, 15, 8).sql())).unwrap();
    assert_eq!(world.state(5), Activity::Busy, "读取尚未并入的日志");
    let contents = || {
        let folder = path.parent().unwrap();
        names(folder).into_iter().filter(|name| name.contains(&id(5))).map(|name| (name.clone(), fs::read(folder.join(name)).unwrap())).collect::<Vec<_>>()
    };
    let before = contents();
    for _ in 0..3 {
        assert_eq!(Reader::open(&path).unwrap().rows("SELECT count(*) FROM steps", &[]).unwrap()[0].integer(0), Some(2));
    }
    assert!(before.len() == 3 && contents() == before, "读取不改动数据库及其日志");
    writer.execute_batch(&format!("BEGIN IMMEDIATE; {} {}", step(1, 15, 3).sql(), execution(0, 1, 4, None))).unwrap();
    assert_eq!(world.state(5), Activity::Busy, "未提交的内容不生效");
    writer.execute_batch("COMMIT").unwrap();
    assert_eq!(world.state(5), Activity::Idle, "提交后更新");
    writer.execute_batch(&step(2, 14, 3).sql()).unwrap();

    // 异常退出后遗留的日志照常读取，且原样保留：以复制的文件代替
    let crashed = World::new();
    for suffix in ["", "-wal", "-shm"] {
        let name = |world: &World| world.path(5).with_file_name(format!("{}.db{suffix}", id(5)));
        fs::create_dir_all(crashed.path(5).parent().unwrap()).unwrap();
        fs::copy(name(&world), name(&crashed)).unwrap();
    }
    let mut crashed = crashed;
    crashed.hold(&[crashed.lock(5)]);
    let log = crashed.path(5).with_file_name(format!("{}.db-wal", id(5)));
    let size = fs::metadata(&log).unwrap().len();
    assert_eq!((crashed.state(5), fs::metadata(&log).unwrap().len()), (Activity::Busy, size));
    assert!(size > 0);

    // 正常关闭后只剩数据库文件；读取时不留下别的文件
    drop(writer);
    assert_eq!(contents().len(), 1);
    assert_eq!(Reader::open(&path).unwrap().rows("SELECT count(*) FROM steps", &[]).unwrap()[0].integer(0), Some(3));
    assert_eq!(contents().len(), 1, "读取已关闭的数据库，不在其文件夹中留下文件");
    assert_eq!(world.state(5), Activity::Busy);

    // 被删除或损坏
    fs::remove_file(&path).unwrap();
    assert!(world.find(5).is_none(), "数据库已删除的对话不显示");
    write(&path, "尚未写完的数据库");
    assert_eq!(world.state(5), Activity::Busy, "暂时无法读取时沿用上次的结果");
    world.source = AntigravitySource::with(world.machine.clone(), world.place.join("gemini"));
    assert_eq!(world.state(5), Activity::Idle, "无法读取的数据库不影响扫描");
}

#[test]
fn opened_conversations() {
    let mut world = World::new();
    create(&world.path(6), None, "", 22);
    let ide = world.place.join("gemini/antigravity-ide");
    create(&database(&ide, &id(7)), None, "", 4);
    world.hold(&[world.lock(6), database(&ide, &id(7))]);
    assert_eq!(world.all().iter().map(|session| session.id.clone()).collect::<Vec<_>>(), [id(7)], "不显示附带的提问；没有 presence 文件夹的旧版本以打开着的数据库为准");
    // 名称不同的进程不看
    world.machine.end(AGY);
    world.machine.add(process(AGY, None, "node", 10));
    world.hold(&[world.lock(6), database(&ide, &id(7))]);
    assert!(world.all().is_empty());
}

/// 不能得知进程持有哪些文件时，由锁文件反查持有者
#[test]
fn conversations_found_by_their_locks() {
    let mut world = World::new();
    let place = world.place.join("别处");
    let own = place.join("presence").join(format!("{}.lock", id(8)));
    write(&own, "");
    create(&database(&place, &id(8)), None, "", 4);
    world.create(1);
    world.create(2);
    world.machine.end(AGY);
    let mut server = with_arguments(process(AGY, None, "Language_Server_windows_x64", 10), &["language_server", "--app_data_dir", place.to_str().unwrap()]);
    server.writable = Read::Missing;
    world.machine.add(server);
    let key = ProcessKey { pid: AGY, started: AGY.into() };
    *world.machine.holders.lock().unwrap() = HashMap::from([(world.lock(1), vec![key]), (own, vec![key]), (world.lock(2), vec![ProcessKey { pid: AGY, started: 1 }])]);
    let mut found: Vec<String> = world.all().into_iter().map(|session| session.id).collect();
    found.sort();
    assert_eq!(found, [id(1), id(8)], "残留的锁文件与进程号已重新使用的不算");

    let folders = |arguments: &[&str], names: &[(&str, &str)]| {
        let process = with_environment(with_arguments(process(9, None, "agy", 1), arguments), names);
        world.machine.end(9);
        world.machine.add(process.clone());
        world.source.folders_of(&process.info)
    };
    let gemini = world.place.join("gemini");
    assert_eq!(folders(&["x"], &[]), ["antigravity-cli", "antigravity", "antigravity-ide"].map(|name| gemini.join(name)));
    let other = world.place.join("other");
    assert_eq!(folders(&["x", &format!("--gemini_dir={}", other.display()), "--app_data_dir=mine"], &[])[3], other.join("mine"));
    assert_eq!(folders(&["x"], &[("JETSKI_APP_DATA_DIR", "named")])[3], gemini.join("named"));
}

#[test]
fn messages() {
    let record = [number(1, 300), bytes(2, "旧"), bytes(2, bytes(3, "新")), vec![4 << 3 | 1], vec![0; 8], vec![5 << 3 | 5], vec![0; 4], number(6, u64::MAX), vec![0x7F]].concat();
    let message = Message(&record);
    assert_eq!((message.integer(&[1]), message.string(&[2, 3]), message.integer(&[6])), (Some(300), Some("新"), Some(-1)), "重复的字段以最后一次为准；末尾有误时先前的仍有效");
    assert_eq!((message.integer(&[4]), message.string(&[1]), message.integer(&[2]), message.integer(&[7])), (None, None, None, None));
    // 长度超出内容、数值未完
    for broken in [&[1 << 3 | 2, 200, 1, 1][..], &[1 << 3, 0x80], &[1 << 3 | 1, 0], &[3], &[]] {
        assert!(Message(broken).string(&[1]).is_none() && Message(broken).integer(&[1]).is_none());
    }
    assert_eq!(Message(&bytes(1, [number(1, 5), number(2, 250_000_000)].concat())).time(&[1]), Some(5250));
}
