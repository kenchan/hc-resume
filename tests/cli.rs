use hc_resume::store::Store;
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener, process::ExitStatusExt},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
const BIN: &str = env!("CARGO_BIN_EXE_hc-resume");
const SID: &str = "11111111-1111-1111-1111-111111111111";
struct Fixture {
    _dir: tempfile::TempDir,
    base: std::path::PathBuf,
    socket: std::path::PathBuf,
    store: Store,
    root: Arc<AtomicU32>,
    done: Arc<AtomicBool>,
    server: Option<thread::JoinHandle<()>>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        if let Some(t) = self.server.take() {
            t.join().unwrap();
        }
    }
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let socket = base.join("core.sock");
        let sessions = base.join("sessions");
        fs::create_dir(&sessions).unwrap();
        let transcript = sessions.join(format!("{SID}.jsonl"));
        fs::write(
            &transcript,
            json!({"type":"session_meta","payload":{"id":SID,"source":"cli"}}).to_string(),
        )
        .unwrap();
        let agent = base.join("codex");
        fs::write(
            &agent,
            format!(
                "#!/bin/sh\ntouch {}/launched\nexec sleep 60\n",
                base.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o700)).unwrap();
        let store = Store {
            dir: base.join("records"),
        };
        {
            let _l = store.lock().unwrap();
            store.save(&json!({"version":3,"program":"codex","terminal":"t1","status":"active","core_id":"test-core","created_ms":1,"session":SID,"executable":agent,"transcript":transcript,"cwd":base,"root":"1-1","env":{"CODEX_HOME":base}})).unwrap();
        }
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let root = Arc::new(AtomicU32::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let (p, d) = (root.clone(), done.clone());
        let server = thread::spawn(move || {
            while !d.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Accepted sockets inherit the listener's non-blocking
                        // mode on macOS, so a read could race the request.
                        stream.set_nonblocking(false).unwrap();
                        let mut line = String::new();
                        BufReader::new(stream.try_clone().unwrap())
                            .read_line(&mut line)
                            .unwrap();
                        let request: Value = serde_json::from_str(&line).unwrap();
                        let result = match request["method"].as_str() {
                            Some("server.status") => json!({"core":{"id":"test-core"}}),
                            Some("terminal.get") => {
                                json!({"address":"t1","pid":p.load(Ordering::SeqCst),"created_ms":1,"keep":true,"state":"live"})
                            }
                            other => panic!("unexpected method {other:?}"),
                        };
                        let _ = writeln!(
                            stream,
                            "{}",
                            json!({"jsonrpc":"2.0","id":1,"result":result})
                        );
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("{e}"),
                }
            }
        });
        Self {
            base: base.to_owned(),
            _dir: dir,
            socket,
            store,
            root,
            done,
            server: Some(server),
        }
    }
    fn command(&self) -> Command {
        let mut c = Command::new(BIN);
        c.env("SHELL", "/usr/bin/true")
            .env("HC_RESUME_STATE", &self.store.dir)
            .env("HC_TERMINAL_ID", "t1")
            .env("HC_TERMINAL_SOCKET", &self.socket)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }
    fn set_executable(&self, path: impl Into<Value>) {
        let mut r = self.store.read("test-core", "t1").unwrap().unwrap();
        r["executable"] = path.into();
        let _l = self.store.lock().unwrap();
        self.store.save(&r).unwrap();
    }
    fn spawn(&self) -> std::process::Child {
        let c = self.command().arg("shell").spawn().unwrap();
        self.root.store(c.id(), Ordering::SeqCst);
        c
    }
}
fn wait(mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "condition timed out"
        );
        thread::sleep(Duration::from_millis(20));
    }
}
#[test]
fn shutdown_preserves_attempt_and_exits_by_signal() {
    let f = Fixture::new();
    let mut child = f.spawn();
    wait(|| f.base.as_path().join("launched").exists());
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    wait(|| child.try_wait().unwrap().is_some());
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
    assert_eq!(
        f.store.read("test-core", "t1").unwrap().unwrap()["status"],
        "attempting"
    );
}
#[test]
fn failed_launch_is_claimed_once_and_falls_back_to_shell() {
    let f = Fixture::new();
    f.set_executable("/does/not/exist");
    let mut child = f.spawn();
    wait(|| child.try_wait().unwrap().is_some());
    assert!(child.wait().unwrap().success());
    let before = f.store.read("test-core", "t1").unwrap().unwrap();
    assert_eq!(before["status"], "attempting");
    let mut child = f.spawn();
    wait(|| child.try_wait().unwrap().is_some());
    assert!(child.wait().unwrap().success());
    assert_eq!(f.store.read("test-core", "t1").unwrap().unwrap(), before);
}
#[test]
fn relative_shell_path_does_not_resolve_in_the_recorded_workspace() {
    let f = Fixture::new();
    let workspace = f.base.as_path();
    let start = tempfile::tempdir().unwrap();
    for (dir, marker) in [(workspace, "workspace"), (start.path(), "start")] {
        let shell = dir.join("login-shell");
        fs::write(
            &shell,
            format!("#!/bin/sh\necho {marker} > {}/ran\n", workspace.display()),
        )
        .unwrap();
        fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
    }
    f.set_executable("/does/not/exist");
    let mut c = f.command();
    let mut child = c
        .arg("shell")
        .env("SHELL", "./login-shell")
        .current_dir(start.path())
        .spawn()
        .unwrap();
    f.root.store(child.id(), Ordering::SeqCst);
    wait(|| child.try_wait().unwrap().is_some());
    assert_eq!(
        fs::read_to_string(workspace.join("ran")).unwrap(),
        "start\n"
    );
}
#[test]
fn invalid_hook_is_nonblocking_and_has_no_stdout() {
    let temp = tempfile::tempdir().unwrap();
    let out = Command::new(BIN)
        .args(["hook", "--agent", "claude"])
        .env("HC_RESUME_STATE", temp.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
}
#[test]
fn resumed_agent_failure_keeps_record_without_retry() {
    let f = Fixture::new();
    let agent = f.base.as_path().join("failing-codex");
    fs::write(&agent, "#!/bin/sh\nexit 3\n").unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700)).unwrap();
    f.set_executable(json!(agent));
    let mut child = f.spawn();
    wait(|| child.try_wait().unwrap().is_some());
    let r = f.store.read("test-core", "t1").unwrap().unwrap();
    assert_eq!(
        (r["status"].as_str(), r["agent_exit"].as_i64()),
        (Some("attempting"), Some(3))
    );
}
#[test]
fn only_the_root_shell_settles_on_its_first_prompt_after_deliberate_exit() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store {
        dir: dir.path().join("records"),
    };
    // settle's parent is this test process, standing in for the root shell.
    let root = format!("{}-1", std::process::id());
    let seed = || {
        let _l = store.lock().unwrap();
        store
            .save(&json!({"core_id":"c1","terminal":"t1","status":"active","session":SID,"root":root}))
            .unwrap();
    };
    // `via_child_shell` runs settle from a shell beneath this process, like an
    // interactive shell under a live agent, with the token it inherited.
    let settle = |status: &str, via_child_shell: bool| {
        let mut c = if via_child_shell {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", "\"$0\" settle --status \"$1\"; exit $?", BIN, status]);
            c
        } else {
            let mut c = Command::new(BIN);
            c.args(["settle", "--status", status]);
            c
        };
        let out = c
            .env("HC_RESUME_STATE", &store.dir)
            .env("HC_TERMINAL_ID", "t1")
            .env("HC_RESUME_ROOT", &root)
            .env("HC_RESUME_CORE", "c1")
            .output()
            .unwrap();
        assert!(out.status.success() && out.stdout.is_empty());
        store.read("c1", "t1").unwrap().unwrap()
    };
    seed();
    assert_eq!(settle("143", false)["agent_exit"], 143);
    assert_eq!(settle("0", false)["status"], "active");
    seed();
    let descendant = settle("0", true);
    assert_eq!(descendant["status"], "active");
    assert!(descendant["agent_exit"].is_null());
    assert_eq!(settle("0", false)["status"], "closed");
}
#[test]
fn record_refuses_another_terminal() {
    let f = Fixture::new();
    let out = f
        .command()
        .args(["record", "t2", SID])
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("only record the terminal"));
}
#[test]
fn settle_asks_the_core_when_the_wrapper_could_not() {
    let f = Fixture::new();
    let root = format!("{}-1", std::process::id());
    {
        let _l = f.store.lock().unwrap();
        f.store
            .save(&json!({"core_id":"test-core","terminal":"t1","status":"active","session":SID,"root":root}))
            .unwrap();
    }
    let out = f
        .command()
        .args(["settle", "--status", "0"])
        .env("HC_RESUME_ROOT", &root)
        .env_remove("HC_RESUME_CORE")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        f.store.read("test-core", "t1").unwrap().unwrap()["status"],
        "closed"
    );
}
