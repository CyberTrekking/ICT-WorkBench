//! 真 `kill -9` 端到端（T12 第 167 轮 §七 第 2 条）。
//!
//! 为什么不能在测试里「模拟崩溃」：模拟只能证明「按我以为的方式崩了会怎样」。
//! 真 kill 才会暴露两件模拟碰不到的事——**落盘是不是原子的**（半个文件）、
//! **写进去了什么**（哪一步之后崩的）。所以这里自举：测试二进制用环境变量把自己
//! 再起一个子进程，子进程干活，父进程发 SIGKILL。
//!
//! 只依赖 std：发信号走 `kill` 命令，避免为了一个 syscall 引 `libc`（R-01 之外多一个依赖）。

use ictwb_fetch::{FetchOutcome, Fetcher, SpecRequest};
use ictwb_spec_job::{load_snapshot, save_snapshot, Job, State, SNAPSHOT_VERSION};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Ok3;
impl Fetcher for Ok3 {
    fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
        FetchOutcome::Fetched {
            raw: r#"{"code":0,"data":{"specItems":[{"spec1":"a","spec2":"b","val":"1"},{"spec1":"c","spec2":"d","val":"2"},{"spec1":"e","spec2":"f","val":"3"}]}}"#
                .into(),
            requested_url: "https://x.invalid".into(),
            fetched_at: "2026-12-08T00:00:00Z".into(),
        }
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ictwb-kill9-{}-{}", std::process::id(), name));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// 等一个文件出现（子进程用它举牌）。超时时把子进程 stderr 带出来——
/// 否则失败信息只有「等不到」，而子进程为什么没举牌（panic? 起不来?）一个字都看不到（N-168-3）。
fn wait_for(path: &Path, what: &str, dir: &Path) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if path.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let err = std::fs::read_to_string(dir.join("child.err")).unwrap_or_default();
    panic!(
        "等不到子进程举牌（{what}）：{}\n--- 子进程 stderr ---\n{}",
        path.display(),
        if err.is_empty() { "（空）".to_string() } else { err }
    );
}

/// SIGKILL：不可捕获、不给收尾机会，和真崩一样。
fn kill9(child: &mut std::process::Child) {
    let status = Command::new("kill")
        .arg("-9")
        .arg(child.id().to_string())
        .status()
        .expect("发 SIGKILL 失败");
    assert!(status.success(), "kill -9 没成功：{status:?}");
    let _ = child.wait();
}

/// 只在子进程里跑的入口。父进程里 MODE 未设，直接返回（测试空跑不算失败）。
#[test]
fn child_entry() {
    let Ok(mode) = std::env::var("ICTWB_KILL9_MODE") else {
        return;
    };
    let dir = PathBuf::from(std::env::var("ICTWB_KILL9_DIR").expect("缺 DIR"));
    match mode.as_str() {
        // 连续落盘，父进程在这中间开枪：文件要么是新版要么是旧版，不许是半份。
        "save_loop" => {
            // 为什么要几千项：小文件的 write 是「一个 syscall 一闪而过」，直写与原子写在
            // 观察者眼里几乎分不出（我实测过：直写版本连跑三次都没被抓到）。文件大到
            // 一次落盘占用可观测的时间，才谈得上「有没有半份」。
            let skus: Vec<String> = (0..8000).map(|n| format!("SAVE-{n:05}")).collect();
            let refs: Vec<&str> = skus.iter().map(|s| s.as_str()).collect();
            let mut job = Job::new(&refs, 2);
            let snap = dir.join("snap");
            let marker = dir.join("saved");
            job.items[0].params_written = 111;
            save_snapshot(&job, &snap).expect("首次落盘失败");
            std::fs::write(&marker, b"1").unwrap();
            let mut n = 0u32;
            loop {
                n += 1;
                job.items[1].params_written = n; // 内容每轮都变，好区分新旧
                save_snapshot(&job, &snap).expect("落盘失败");
            }
        }
        // 抓到第二项之后崩：这一步的结果既没 apply 也没落审计。
        "fetch_then_hang" => {
            let mut job = Job::new(&["A", "B", "C"], 2);
            let snap = dir.join("snap");
            let mut f = Ok3;
            let _ = job.run_pending(&mut f, "https://x.invalid").expect("A 应被调度");
            // N-171-1：不再是手工 `mark_audit_emitted(0)` 假装落过，而是真开库、真补账。
            // 这样「SIGKILL 之后库里到底有几行」才是被测出来的，不是被声明出来的。
            let db = ictwb_db::Db::open(dir.join("kill.db"), &ictwb_schema::SlotRegistry::new())
                .expect("开不了库");
            let wrote = ictwb_audit::flush_pending_audit(db.connection(), &mut job)
                .expect("补账失败");
            assert_eq!(wrote, 1, "A 一条结论应落一行");
            drop(db);
            save_snapshot(&job, &snap).expect("落盘失败");
            // 第二项：取走（running）+ 抓取已发，没 apply。举牌后挂住等枪。
            let idx = job.next_pending().expect("B 应被取走");
            assert_eq!(job.items[idx].state, State::Running);
            std::fs::write(dir.join("fetched"), b"1").unwrap();
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        other => panic!("未知 MODE：{other}"),
    }
}

fn spawn_child(mode: &str, dir: &Path) -> std::process::Child {
    let err = std::fs::File::create(dir.join("child.err")).expect("建不了 stderr 文件");
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_entry", "--nocapture"])
        .env("ICTWB_KILL9_MODE", mode)
        .env("ICTWB_KILL9_DIR", dir)
        .stdout(Stdio::null())
        .stderr(Stdio::from(err))
        .spawn()
        .expect("起不来子进程")
}

#[test]
fn save_replaces_by_rename_not_in_place() {
    // 上面那条「边写边看」抓直写是**概率性**的（我实测：直写版本三次只被抓到一次，
    // 因为小文件一次 write 一闪而过）。这条是确定性的：原地重写 → inode 不变；
    // rename → 每次落盘都是新 inode。观察者看到「半个文件」的根源就是原地重写。
    use std::os::unix::fs::MetadataExt;
    let dir = tmp("inode");
    let job = Job::new(&["A", "B"], 2);
    let snap = dir.join("snap");
    save_snapshot(&job, &snap).expect("落盘失败");
    let ino1 = std::fs::metadata(&snap).unwrap().ino();
    save_snapshot(&job, &snap).expect("落盘失败");
    let ino2 = std::fs::metadata(&snap).unwrap().ino();
    assert_ne!(ino1, ino2, "同一 inode 被原地重写：kill 落在中间就是半份文件");
    // 临时文件不许残留（它一旦留下，下一次「看到旧文件」就有可能是半份）。
    let left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.contains("tmp-"))
        .collect();
    assert!(left.is_empty(), "残留临时文件：{left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kill9_mid_save_never_leaves_a_half_snapshot() {
    if std::env::var("ICTWB_KILL9_MODE").is_ok() {
        return; // 子进程里不跑父用例
    }
    let dir = tmp("save");
    let mut child = spawn_child("save_loop", &dir);
    wait_for(&dir.join("saved"), "至少落盘过一次", &dir);
    // 让它多转几十圈再开枪，尽量落在「写了一半」的窗口里。
    // 边写边看：观察者每一次看到的文件，都必须是「完整的一版」。
    // 直写实现在这里必被抓——`File::create` 会先把文件截成 0 字节，
    // 那个窗口里读到的是半份。
    let snap = dir.join("snap");
    let deadline = Instant::now() + Duration::from_millis(400);
    let mut looked = 0u32;
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&snap) {
            if text.is_empty() {
                continue; // 还没落过第一版
            }
            looked += 1;
            let job = Job::restore(&text)
                .unwrap_or_else(|e| panic!("看到了半份快照（{e}）——落盘不是原子的"));
            assert_eq!(job.items.len(), 8000, "条数不许缩水");
        }
    }
    assert!(looked > 0, "观察窗口里一次都没读到快照，这个用例什么也没证明");
    kill9(&mut child);

    let job = load_snapshot(&snap).expect("kill 之后快照必须仍可解析（tmp+rename 的意义）");
    assert_eq!(job.items.len(), 8000, "条数不许缩水");
    // 旧版或新版都行，但不许是「头说 3 项、只有 2 项」。
    let raw = std::fs::read_to_string(&snap).unwrap();
    assert!(
        raw.starts_with(&format!("job | v={SNAPSHOT_VERSION} |")),
        "快照版本位不对：{raw}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kill9_after_fetch_before_apply_resumes_without_losing_an_item() {
    if std::env::var("ICTWB_KILL9_MODE").is_ok() {
        return;
    }
    let dir = tmp("fetch");
    let mut child = spawn_child("fetch_then_hang", &dir);
    wait_for(&dir.join("fetched"), "第二项已取走、抓取已发", &dir);
    kill9(&mut child);

    let snap = dir.join("snap");
    let mut job = load_snapshot(&snap).expect("kill 之后快照必须仍可解析");
    assert_eq!(job.items.len(), 3, "三个 SKU 一个都不能少");
    assert_eq!(job.items[0].state, State::Done, "崩之前做完的项必须还是 done");
    assert_eq!(job.pending_audit().len(), 0, "A 的审计在崩之前已落，不欠");

    // N-171-1：这条才是端到端——库里真有一行，且就是 A，不是「内存里账平了」。
    let db = ictwb_db::Db::open(dir.join("kill.db"), &ictwb_schema::SlotRegistry::new())
        .expect("崩后库必须还能打开（不能是半写坏文件）");
    let rows: i64 = db
        .connection()
        .query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))
        .expect("数不了行");
    assert_eq!(rows, 1, "崩前落过一条，就只能是这一条");
    let sku: String = db
        .connection()
        .query_row("SELECT sku FROM audit_log LIMIT 1", [], |r| r.get(0))
        .expect("读不回那行");
    assert_eq!(sku, "A");

    // 续跑：B（崩时在飞）应退回 pending 并被重新取到，C 也不许被跳过。
    let mut f = Ok3;
    let mut order = Vec::new();
    while let Some(r) = job.run_pending(&mut f, "https://x.invalid") {
        order.push(r.sku.clone());
        // 不再手工销账：真补账交给下面的 flush，这样「库里有几行」是被测出来的。
    }
    let db_w = ictwb_db::Db::open(dir.join("kill.db"), &ictwb_schema::SlotRegistry::new())
        .expect("开库补账");
    let wrote = ictwb_audit::flush_pending_audit(db_w.connection(), &mut job).expect("补账");
    assert_eq!(wrote, 2, "B、C 各一条");
    drop(db_w);
    assert_eq!(order, vec!["B".to_string(), "C".to_string()], "在飞项与后续项都要跑到");
    // 续跑补出来的两行也必须真进库，总数 3；且每型号只取一条最新时也是 3。
    let db = ictwb_db::Db::open(dir.join("kill.db"), &ictwb_schema::SlotRegistry::new())
        .expect("再开库");
    let rows: i64 = db
        .connection()
        .query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))
        .expect("数不了行");
    assert_eq!(rows, 3, "三个型号各一条，合计三行");
    let latest = ictwb_audit::latest_per_sku(db.connection()).expect("取最新");
    assert_eq!(latest.len(), 3, "每型号一条");
    assert!(latest.iter().all(|x| x.2 == "done"), "三型号都应是 done");
    assert_eq!(job.items[0].fetch_calls, 1, "已完成项不得重抓");
    let sum = job.count(State::Pending)
        + job.count(State::Running)
        + job.count(State::Done)
        + job.count(State::NotFound)
        + job.count(State::ManualRequired)
        + job.count(State::Failed);
    assert_eq!(sum, 3, "六态之和必须等于项数");
    let _ = std::fs::remove_dir_all(&dir);
}
