//! 由原版 `tests/watchdog.swift` 的 `testPauseList` 逐条移植，断言中的说明与原版相同。末尾为桌面版另有的各项。

use super::*;
use std::cell::RefCell;

const START: Millis = 5_000_000_000;

fn key(pid: u32) -> ProcessKey {
    ProcessKey { pid, started: 1 }
}

fn item(pid: u32) -> Item {
    Item {
        id: new_id(),
        at: START,
        keys: vec![key(pid)],
        holders: vec![],
        root: None,
        cause: None,
        session: "会话".into(),
        process: format!("p{pid}"),
        memory: 1,
        reason: "r".into(),
        automatic: true,
        deadline: None,
        condition: Condition::Always,
        spares_listeners: true,
        resumes_when_calm: false,
        was_paused: false,
        reminded_at: START,
    }
}

fn until(pid: u32, deadline: u64, condition: Condition) -> Item {
    Item { deadline: Some(Duration::from_secs(deadline)), condition, ..item(pid) }
}

struct Scene {
    list: PauseList,
    stopped: RefCell<HashSet<u32>>,
    alive: RefCell<HashSet<u32>>,
}

/// 一次采样时的状况
#[derive(Clone, Copy, Default)]
struct At {
    tight: bool,
    critical: bool,
    calm: bool,
    /// 距开始的秒数
    after: Millis,
    forbidden: bool,
}

impl Scene {
    fn step(&mut self, uptime: u64, at: At) -> Vec<String> {
        let Scene { list, stopped, alive } = self;
        let situation = Situation { tight: at.tight, critical: at.critical, calm: at.calm };
        let decisions = list.step(Duration::from_secs(uptime), situation, START + at.after * 1000, |key| stopped.borrow().contains(&key.pid), |key| alive.borrow().contains(&key.pid), |_| !at.forbidden);
        decisions.iter().map(told).collect()
    }

    fn stop(&self, pids: &[u32]) {
        self.stopped.borrow_mut().extend(pids);
        self.alive.borrow_mut().extend(pids);
    }

    fn remove(&mut self, pid: u32) -> Vec<u32> {
        self.list.remove(&[key(pid)]).iter().map(|key| key.pid).collect()
    }

    fn names(&self) -> Vec<&str> {
        self.list.items.iter().map(|item| item.process.as_str()).collect()
    }
}

fn told(decision: &Decision) -> String {
    match decision {
        Decision::Terminate(item) => format!("结束 {}", item.process),
        Decision::Keep(item) => format!("保持 {}", item.process),
        Decision::Resume(item) => format!("恢复 {}", item.process),
        Decision::Remind(item) => format!("提醒 {}", item.process),
        Decision::Release(keys) => format!("放行 {:?}", keys.iter().map(|key| key.pid).collect::<Vec<_>>()),
        Decision::Slipped(item) => format!("未能暂停 {}", item.process),
    }
}

fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("sessions-helper-pauses-{}", uuid::Uuid::new_v4()))
}

#[test]
fn paused_processes_are_looked_after() {
    let path = folder().join("inner/paused.json");
    let all = HashSet::from([1, 2, 3, 4, 5, 6]);
    let mut s = Scene { list: PauseList::open(Some(path.clone())), stopped: RefCell::new(all.clone()), alive: RefCell::new(all) };
    let (calm, critical) = (At { calm: true, ..At::default() }, At { critical: true, ..At::default() });
    use Condition::*;

    s.list.add(until(1, 10, Critical));
    s.list.add(until(2, 10, Tight));
    s.list.add(item(3));
    assert!(s.list.remaining(Duration::from_secs(4)) == Some(Duration::from_secs(6)) && s.step(9, critical).is_empty(), "等待期间不结束");
    assert_eq!(s.step(10, At { tight: true, ..At::default() }), ["保持 p1", "结束 p2"], "期满时重新核对：不再告急的不结束");
    s.remove(2);
    assert!(s.step(11, At::default()).is_empty() && s.step(80, calm) == ["恢复 p1"], "内存恢复正常后自动继续运行");
    s.remove(1);
    assert!(s.step(90, At { after: 3600, ..At::default() }) == ["提醒 p3"] && s.step(91, At { after: 3700, ..At::default() }).is_empty(), "仍处于暂停状态的，每小时提醒一次");
    s.list.add(until(3, 100, Critical));
    assert!(s.step(100, At::default()) == ["保持 p3"] && s.step(200, calm).is_empty(), "先前已暂停的进程，取消结束后仍保持暂停");
    s.list.add(until(1, 10, Always));
    assert_eq!(s.step(10, At { forbidden: true, ..At::default() }), ["保持 p1"], "期满时设置已更改、用户已选择继续运行或已开始监听端口的，不结束");
    s.list.add(until(1, 20, Always));
    s.stopped.borrow_mut().remove(&1);
    assert!(s.step(15, At::default()).is_empty() && s.step(20, At::default()) == ["结束 p1"], "等待期间又运行起来的进程，期满仍予结束");
    s.remove(1);
    s.list.add(item(1));
    assert!(s.step(21, At { after: 5, ..At::default() }) == ["未能暂停 p1"] && s.names() == ["p3"], "刚暂停就又运行起来的，说明暂停无效");

    // 一并停下的 shell
    s.list.add(Item { holders: vec![(key(5), vec![key(50), key(51)])], ..item(5) });
    s.list.add(Item { holders: vec![(key(6), vec![key(50)])], ..item(6) });
    assert_eq!(s.remove(5), [51], "仍有其他暂停的进程需要时，shell 暂不恢复");
    s.alive.borrow_mut().remove(&6);
    assert_eq!(s.step(30, At::default()), ["放行 [50]"], "暂停的进程自行退出后，恢复等待它的 shell");

    // 同一项中的各进程分属不同命令，各自的 shell 随各自的进程恢复
    s.stop(&[7, 8]);
    let pair = Item { keys: vec![key(7), key(8)], holders: vec![(key(7), vec![key(70)]), (key(8), vec![key(80)])], ..item(7) };
    s.list.add(pair.clone());
    assert!(s.remove(7) == [70] && s.remove(8) == [80], "只恢复其中一个进程时，等待它的 shell 随之恢复");
    // 同一进程先后暂停两次
    s.list.add(pair);
    s.list.add(Item { holders: vec![(key(7), vec![key(70)])], ..until(7, 1000, Always) });
    assert!(s.remove(7) == [70] && s.remove(8) == [80], "同一进程先后两次暂停后，等待它的 shell 仍会恢复");
    s.stop(&[9, 10]);
    s.list.add(Item { automatic: false, ..item(9) });
    s.list.add(Item { holders: vec![(key(10), vec![key(9)])], ..item(10) });
    assert!(s.remove(10).is_empty() && s.remove(9).is_empty(), "用户手动暂停的 shell 不随其中的进程恢复");

    // 两次取消结束，之后仍自动继续运行
    s.list.add(until(1, 10, Critical));
    s.stop(&[1]);
    s.step(10, At::default());
    s.list.add(until(1, 40, Critical));
    s.step(40, At::default());
    assert!(s.step(400, calm).contains(&"恢复 p1".to_string()), "先后两次取消结束的进程，内存恢复正常后仍自动继续运行");
    s.remove(1);
    s.list.add(until(4, 200, Always));
    let mut again = PauseList::open(Some(path.clone()));
    assert_eq!(again.items, s.list.items, "保存到磁盘");
    assert_eq!(again.items.iter().map(|item| item.process.as_str()).collect::<Vec<_>>(), ["p3", "p4"]);
    let decisions = again.recover(START, |key| s.stopped.borrow().contains(&key.pid));
    assert_eq!(decisions.iter().map(told).collect::<Vec<_>>(), ["提醒 p3", "恢复 p4"], "重新启动后：等待结束的恢复运行，其余重新提醒");
    let mut saved: Vec<Value> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    saved.insert(0, json!({ "id": "坏的一项" }));
    saved.insert(1, json!(5));
    std::fs::write(&path, Value::from(saved).to_string()).unwrap();
    assert_eq!(PauseList::open(Some(path.clone())).items.len(), 2, "一项无法识别时，其余的照常读取");
    std::fs::write(&path, r#"[{"keys":[{"pid":3,"started":1}],"holders":[{"pid":30,"started":1}],"process":"旧","date":0}]"#).unwrap();
    let mut previous = PauseList::open(Some(path.clone()));
    assert!(previous.items[0].process == "旧" && previous.remove(&[key(3)]) == [key(30)], "较早版本保存的内容仍可处理");
    again.remove(&[key(3), key(4)]);
    assert!(!path.exists(), "没有暂停的进程时不留文件");
    again.add(Item { automatic: false, ..item(3) });
    assert_eq!(again.held(), HashSet::from([key(3)]), "手动暂停的进程不由看护逻辑处理");
    again.add(item(4));
    assert_eq!(again.held(), HashSet::from([key(3)]), "由看护逻辑暂停的仍归它处理");
    again.remove(&[key(3), key(4)]);
    std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
}

/// 暂停之前即已写入，守护由此得知须恢复哪些进程
#[test]
fn intentions_are_written_first() {
    let path = folder().join("paused.json");
    let mut list = PauseList::open(Some(path.clone()));
    let large = ProcessKey { pid: 7, started: 134_000_000_000_000_001 };
    list.announce(&Item { keys: vec![large], ..item(7) }).unwrap();
    assert!(list.items.is_empty() && saved(&std::fs::read(&path).unwrap()) == (vec![large], vec![]));
    // 没有暂停成功
    list.save();
    assert!(!path.exists());
    list.add(Item { keys: vec![large, key(8)], holders: vec![(large, vec![key(70), key(71)]), (key(8), vec![key(71), large])], ..item(7) });
    assert_eq!(saved(&std::fs::read(&path).unwrap()), (vec![large, key(8)], vec![key(70), key(71)]), "先恢复进程，再恢复 shell，各一次");
    assert_eq!(PauseList::open(Some(path.clone())).items, list.items);
    assert_eq!(saved(b"not json"), (vec![], vec![]));
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    // 写不进去的不得暂停
    let blocked = folder();
    std::fs::write(&blocked, "").unwrap();
    assert!(PauseList::open(Some(blocked.join("paused.json"))).announce(&item(1)).is_err());
    std::fs::remove_file(blocked).unwrap();
}

/// 上次运行以来重新开机或进程号被重用的：不再停着，因此不恢复、不提醒
#[test]
fn reused_numbers_are_not_touched() {
    let mut list = PauseList::open(None);
    list.add(Item { holders: vec![(key(1), vec![key(10)])], ..until(1, 5, Condition::Always) });
    list.add(item(2));
    let decisions = list.recover(START, |_| false);
    assert_eq!(decisions, [Decision::Release(vec![key(10)])], "只放行为它停下的 shell，执行时另行核对启动时间");
    assert!(list.items.is_empty());
}

/// 与原版逐步比较，用法见 `scripts/compare-watchdog.swift`
#[test]
#[ignore = "须先由原版写出"]
fn same_as_the_original() {
    use std::io::{BufRead, BufReader};
    let pids = |value: &Value| value.as_array().unwrap().iter().map(|pid| pid.as_u64().unwrap() as u32).collect::<Vec<_>>();
    let sorted = |keys: &[ProcessKey]| {
        let mut pids: Vec<u32> = keys.iter().map(|key| key.pid).collect();
        pids.sort();
        format!("{pids:?}")
    };
    let told = |item: &Item| {
        let deadline = item.deadline.map_or("-".into(), |deadline| deadline.as_secs().to_string());
        format!("{} {:?} {deadline} {} {} {}", item.process, item.keys.iter().map(|key| key.pid).collect::<Vec<_>>(), item.resumes_when_calm, item.was_paused, (item.reminded_at - START) / 1000)
    };
    let mut steps = 0;
    for line in BufReader::new(std::fs::File::open(std::env::var("PAUSES_CASES").expect("PAUSES_CASES 为原版写出的文件")).unwrap()).lines() {
        let scene: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let mut list = PauseList::open(None);
        for (index, step) in scene["steps"].as_array().unwrap().iter().enumerate() {
            let (uptime, at) = (Duration::from_secs_f64(step["uptime"].as_f64().unwrap()), START + (step["wall"].as_f64().unwrap() * 1000.0) as Millis);
            let flag = |name: &str| step[name].as_bool().unwrap();
            let out: Vec<String> = match step["do"].as_str().unwrap() {
                "add" => {
                    list.add(Item {
                        at,
                        reminded_at: at,
                        process: step["process"].as_str().unwrap().into(),
                        keys: pids(&step["keys"]).into_iter().map(key).collect(),
                        holders: step["holders"].as_array().unwrap().iter().map(|pair| (key(pair[0].as_u64().unwrap() as u32), pids(&pair[1]).into_iter().map(key).collect())).collect(),
                        deadline: step["deadline"].as_f64().map(Duration::from_secs_f64),
                        condition: serde_json::from_value(step["condition"].clone()).unwrap(),
                        automatic: flag("automatic"),
                        ..item(1)
                    });
                    vec![]
                }
                "remove" => vec![sorted(&list.remove(&pids(&step["keys"]).into_iter().map(key).collect::<Vec<_>>()))],
                _ => {
                    let (stopped, alive) = (pids(&step["stopped"]), pids(&step["alive"]));
                    let situation = Situation { tight: flag("tight"), critical: flag("critical"), calm: flag("calm") };
                    let decisions = list.step(uptime, situation, at, |key| stopped.contains(&key.pid), |key| alive.contains(&key.pid), |_| flag("may"));
                    decisions.iter().map(|decision| match decision {
                        Decision::Terminate(item) => "terminate ".to_string() + &told(item),
                        Decision::Keep(item) => "keep ".to_string() + &told(item),
                        Decision::Resume(item) => "resume ".to_string() + &told(item),
                        Decision::Remind(item) => "remind ".to_string() + &told(item),
                        Decision::Release(keys) => format!("release {}", sorted(keys)),
                        Decision::Slipped(item) => "slipped ".to_string() + &told(item),
                    }).collect()
                }
            };
            let items: Vec<String> = list.items.iter().map(|item| {
                let mut holders: Vec<String> = item.holders.iter().map(|(key, shells)| format!("{}:{:?}", key.pid, shells.iter().map(|key| key.pid).collect::<Vec<_>>())).collect();
                holders.sort();
                format!("{} {}", told(item), holders.join(","))
            }).collect();
            let held: Vec<ProcessKey> = list.held().into_iter().collect();
            let found = json!({ "out": out, "items": items, "held": sorted(&held), "remaining": list.remaining(uptime).map(|time| time.as_secs_f64()) });
            let expected = json!({ "out": step["out"], "items": step["items"], "held": format!("{:?}", pids(&step["held"])), "remaining": step["remaining"].as_f64() });
            assert_eq!(found, expected, "情形 {}，第 {index} 步：{}", scene["seed"], step["do"]);
            steps += 1;
        }
    }
    println!("共 {steps} 步，全部相同");
}
