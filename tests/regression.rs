//! Process regressions against a private fake core: real ancestry, real
//! signals and fake agents.
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::UnixListener, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_hc-resume");
const SID: &str = "11111111-1111-4111-8111-111111111111";
const SID2: &str = "22222222-2222-4222-8222-222222222222";
/// The root token of the shell the fixture's processes run in.
const ROOT: &str = "9-1";

fn wait_for(what: &str, cond: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(8);
    while !cond() {
        assert!(Instant::now() < until, "timed out: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// A terminal `t1` whose root is the first hc-resume process the fixture
/// spawns (or a preset PID), with the recovery wrapper or `argv` in the
/// foreground.
struct Core {
    root: Arc<Mutex<Option<u32>>>,
    wrapper: Arc<AtomicBool>,
    argv: Arc<Mutex<Value>>,
    foreground: Arc<Mutex<Option<u32>>>,
    done: Arc<AtomicBool>,
    server: Option<thread::JoinHandle<()>>,
}

impl Core {
    fn start(socket: &Path) -> Self {
        let listener = UnixListener::bind(socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let root = Arc::new(Mutex::new(None));
        let wrapper = Arc::new(AtomicBool::new(false));
        let argv = Arc::new(Mutex::new(json!(["codex"])));
        let foreground = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(false));
        let (r, w, a, fg, d) = (
            root.clone(),
            wrapper.clone(),
            argv.clone(),
            foreground.clone(),
            done.clone(),
        );
        let server = thread::spawn(move || {
            while !d.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_err() {
                    continue;
                }
                let request: Value = serde_json::from_str(&line).unwrap();
                let pid = r.lock().unwrap().unwrap_or(0);
                let wrapped = w.load(Ordering::SeqCst);
                let argv = if wrapped {
                    json!(["hc-resume", "shell"])
                } else {
                    a.lock().unwrap().clone()
                };
                let fg = if wrapped {
                    pid
                } else {
                    fg.lock().unwrap().unwrap_or(pid + 1)
                };
                let result = if request["method"] == "server.status" {
                    json!({"core":{"id":"core"}})
                } else {
                    json!({"pid":pid,"foreground":{"pid":fg,"argv":argv},"address":"t1","keep":true,"state":"live","created_ms":123})
                };
                let _ = writeln!(stream, "{}", json!({ "result": result }));
            }
        });
        Core {
            root,
            wrapper,
            argv,
            foreground,
            done,
            server: Some(server),
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
        if let Some(t) = self.server.take() {
            let _ = t.join();
        }
    }
}

struct Fixture {
    base: PathBuf,
    record: PathBuf,
    transcript: PathBuf,
    core: Core,
    children: Vec<Child>,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("hc-regression-")
            .tempdir()
            .unwrap();
        let base = dir.path().to_path_buf();
        fs::create_dir_all(base.join("records/core")).unwrap();
        let transcript = base.join(format!("cx/sessions/{SID}.jsonl"));
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::write(
            &transcript,
            json!({"type":"session_meta","payload":{"id":SID,"source":"cli","cwd":base}})
                .to_string(),
        )
        .unwrap();
        let claude = base.join(format!("cl/projects/test/{SID2}.jsonl"));
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        fs::write(&claude, json!({"sessionId":SID2,"cwd":base}).to_string()).unwrap();
        let f = Fixture {
            record: base.join("records/core/t1.json"),
            transcript,
            core: Core::start(&base.join("sock")),
            children: Vec::new(),
            base,
            _dir: dir,
        };
        f.script("shell", "touch \"$FIX/shell-reached\"\n");
        f.script("codex", "");
        f
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.base.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn seed(&self) {
        fs::write(
            &self.record,
            json!({"terminal":"t1","core_id":"core","created_ms":123,"session":SID,"executable":self.base.join("codex"),"program":"codex","status":"active","root":"9-1","cwd":self.base,"transcript":self.transcript,"env":{"CODEX_HOME":self.base.join("cx")}}).to_string(),
        )
        .unwrap();
    }

    /// Runs hc-resume in its own session with stderr in the returned log.
    fn spawn(&mut self, args: &[&str], payload: Option<Value>) -> (usize, PathBuf) {
        let b = &self.base;
        let log = b.join(format!("log-{}", self.children.len()));
        let mut cmd = Command::new(BIN);
        cmd.args(args);
        for (key, _) in std::env::vars() {
            if ["HC_", "CODEX_", "CLAUDE_"]
                .iter()
                .any(|p| key.starts_with(p))
            {
                cmd.env_remove(key);
            }
        }
        cmd.env("PATH", format!("{}:/usr/bin:/bin", b.display()))
            .env("FIX", b)
            .env("RESUME_BIN", BIN)
            .env("HC_TERMINAL_ID", "t1")
            .env("HC_TERMINAL_SOCKET", b.join("sock"))
            .env("HC_RESUME_ROOT", ROOT)
            .env("SHELL", b.join("shell"))
            .env("HC_RESUME_STATE", b.join("records"))
            .env("HOME", b)
            .env("CODEX_HOME", b.join("cx"))
            .env("CLAUDE_CONFIG_DIR", b.join("cl"))
            .stdin(if payload.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::null())
            .stderr(File::create(&log).unwrap());
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
        self.core.root.lock().unwrap().get_or_insert(child.id());
        if let Some(p) = payload {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(p.to_string().as_bytes())
                .unwrap();
        }
        self.children.push(child);
        (self.children.len() - 1, log)
    }

    fn wait_child(&mut self, i: usize) -> i32 {
        let child = &mut self.children[i];
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status.code().unwrap_or(-1);
            }
            assert!(Instant::now() < until, "hc-resume did not exit");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for child in &mut self.children {
            unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
            let _ = child.wait();
        }
    }
}

const NESTED_AGENT: &str = r#"
#include <libgen.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>
int main(int argc, char **argv) {
  int outer = strcmp(basename(argv[0]), "codex") == 0;
  pid_t p = fork();
  if (p == 0) {
    if (outer) execl("./claude", "claude", (char*)0);
    else execl(getenv("RESUME_BIN"), "hc-resume", "hook", "--agent", "claude", (char*)0);
    return 1;
  }
  waitpid(p, 0, 0);
  if (outer) {
    FILE *f = fopen("waiting", "w"); fclose(f);
    while (access("quit", F_OK) != 0) usleep(10000);
  }
}
"#;

#[test]
fn cross_harness_child_cannot_replace_recovered_parent() {
    let mut f = Fixture::new();
    let b = f.base.clone();
    f.seed();
    f.core.wrapper.store(true, Ordering::SeqCst);
    fs::write(b.join("agent.c"), NESTED_AGENT).unwrap();
    let cc = Command::new("cc")
        .arg(b.join("agent.c"))
        .arg("-o")
        .arg(b.join("codex"))
        .status()
        .unwrap();
    assert!(cc.success());
    std::os::unix::fs::symlink(b.join("codex"), b.join("claude")).unwrap();
    let payload = json!({"hook_event_name":"SessionStart","session_id":SID2,"transcript_path":b.join(format!("cl/projects/test/{SID2}.jsonl")),"cwd":b});
    let (shell, log) = f.spawn(&["shell"], Some(payload));
    wait_for("nested hook finished", || b.join("waiting").exists());
    let saved = read(&f.record);
    assert_eq!(
        (&saved["program"], &saved["session"]),
        (&json!("codex"), &json!(SID))
    );
    assert!(fs::read_to_string(&log).unwrap().contains("hook skipped"));
    fs::write(b.join("quit"), "").unwrap();
    f.wait_child(shell);
}

#[test]
fn registration_after_failed_attempt_becomes_active() {
    let mut f = Fixture::new();
    *f.core.root.lock().unwrap() = Some(std::process::id());
    for (age, expected) in [(60.0, "active"), (0.0, "attempting")] {
        fs::write(
            &f.record,
            json!({"terminal":"t1","core_id":"core","created_ms":123,"session":SID,"program":"codex","status":"attempting","attempt_root":ROOT,"attempt_at":hc_resume::now() - age,"root":ROOT,"cwd":f.base,"transcript":f.transcript}).to_string(),
        )
        .unwrap();
        let (register, _) = f.spawn(&["record", "t1", SID], None);
        assert_eq!(f.wait_child(register), 0);
        assert_eq!(read(&f.record)["status"], expected, "attempt {age}s ago");
    }
}

#[test]
fn bookkeeping_failure_does_not_abandon_child() {
    let mut f = Fixture::new();
    let b = f.base.clone();
    f.seed();
    f.core.wrapper.store(true, Ordering::SeqCst);
    f.script(
        "codex",
        "echo $$ > \"$FIX/launched\"\nwhile [ ! -f \"$FIX/quit\" ]; do /bin/sleep .1; done\n",
    );
    let (shell, log) = f.spawn(&["shell"], None);
    let launched = b.join("launched");
    wait_for("agent launched", || {
        fs::read_to_string(&launched).is_ok_and(|s| s.ends_with('\n'))
    });
    let child: i32 = fs::read_to_string(&launched)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let saved = fs::read_to_string(&f.record).unwrap();
    fs::write(&f.record, r#"{"incomplete":"#).unwrap();
    wait_for("supervision continued", || {
        fs::read_to_string(&log)
            .unwrap()
            .contains("continuing supervision")
    });
    assert!(f.children[shell].try_wait().unwrap().is_none());
    assert!(!b.join("shell-reached").exists());
    assert_eq!(unsafe { libc::kill(child, 0) }, 0, "agent is still alive");
    fs::write(&f.record, saved).unwrap();
    fs::write(b.join("quit"), "").unwrap();
    assert_eq!(f.wait_child(shell), 0);
    assert_eq!(read(&f.record)["status"], "closed");
}

#[test]
fn print_mode_claude_inside_claude_cannot_replace_its_record() {
    let mut f = Fixture::new();
    let b = f.base.clone();
    *f.core.argv.lock().unwrap() = json!(["claude"]);
    f.script("claude", "");
    let transcript = |sid: &str| b.join(format!("cl/projects/test/{sid}.jsonl"));
    fs::write(
        transcript(SID),
        json!({"sessionId":SID,"cwd":b}).to_string(),
    )
    .unwrap();
    let hook = |f: &mut Fixture, sid: &str, source: &str| {
        let payload = json!({"hook_event_name":"SessionStart","source":source,"session_id":sid,"transcript_path":transcript(sid),"cwd":b});
        let (i, _) = f.spawn(&["hook", "--agent", "claude"], Some(payload));
        assert_eq!(f.wait_child(i), 0);
        read(&f.record)["session"].clone()
    };
    assert_eq!(hook(&mut f, SID, "startup"), SID);
    assert_eq!(
        read(&f.record)["env"],
        json!({"CLAUDE_CONFIG_DIR":b.join("cl")}),
        "only the agent's own variables"
    );
    assert_eq!(
        read(&f.record)["executable"],
        json!(b.join("claude")),
        "found in the agent's PATH"
    );
    assert_eq!(hook(&mut f, SID2, "startup"), SID, "nested claude -p");
    assert_eq!(hook(&mut f, SID2, "clear"), SID2, "switch within the owner");
    // No prompt saw the owner exit (no init line, or a sub-shell), but a new
    // foreground process is a new top-level agent.
    *f.core.foreground.lock().unwrap() = Some(1);
    assert_eq!(hook(&mut f, SID, "startup"), SID, "new top-level claude");
}

#[test]
fn resumed_agent_can_switch_after_a_previous_signal_exit() {
    let mut f = Fixture::new();
    let b = f.base.clone();
    f.seed();
    let mut seeded = read(&f.record);
    seeded["agent_exit"] = json!(143);
    fs::write(&f.record, seeded.to_string()).unwrap();
    f.core.wrapper.store(true, Ordering::SeqCst);
    let switched = b.join(format!("cx/sessions/{SID2}.jsonl"));
    fs::write(
        &switched,
        json!({"type":"session_meta","payload":{"id":SID2,"source":"cli","cwd":b}}).to_string(),
    )
    .unwrap();
    fs::write(
        b.join("switch.json"),
        json!({"hook_event_name":"SessionStart","session_id":SID2,"transcript_path":switched,"cwd":b}).to_string(),
    )
    .unwrap();
    f.script(
        "codex",
        // Without codex in PATH, only the record knows the executable.
        "PATH=/usr/bin:/bin \"$RESUME_BIN\" hook --agent codex < \"$FIX/switch.json\"\ntouch \"$FIX/switched\"\nwhile [ ! -f \"$FIX/quit\" ]; do /bin/sleep .1; done\n",
    );
    let (shell, log) = f.spawn(&["shell"], None);
    wait_for("resumed agent switched", || b.join("switched").exists());
    let saved = read(&f.record);
    assert_eq!(
        saved["session"],
        SID2,
        "{}",
        fs::read_to_string(&log).unwrap()
    );
    assert!(saved["agent_exit"].is_null());
    assert_eq!(saved["executable"], json!(b.join("codex")));
    fs::write(b.join("quit"), "").unwrap();
    assert_eq!(f.wait_child(shell), 0);
}

#[test]
fn resumed_agent_gets_its_variables_only_as_recorded() {
    for recorded in [true, false] {
        let mut f = Fixture::new();
        let b = f.base.clone();
        f.seed();
        // Recorded spelled differently from what the wrapper inherits.
        let recorded_home = format!("{}/./cx", b.display());
        if recorded {
            let mut r = read(&f.record);
            r["env"]["CODEX_HOME"] = json!(recorded_home);
            fs::write(&f.record, r.to_string()).unwrap();
        } else {
            // An agent started without CODEX_HOME used the default home.
            let transcript = b.join(format!(".codex/sessions/{SID}.jsonl"));
            fs::create_dir_all(transcript.parent().unwrap()).unwrap();
            fs::copy(&f.transcript, &transcript).unwrap();
            let mut r = read(&f.record);
            r.as_object_mut().unwrap().remove("env");
            r["transcript"] = json!(transcript);
            fs::write(&f.record, r.to_string()).unwrap();
        }
        f.core.wrapper.store(true, Ordering::SeqCst);
        f.script("codex", "echo \"${CODEX_HOME-unset}\" > \"$FIX/seen\"\n");
        let (shell, _) = f.spawn(&["shell"], None);
        assert_eq!(f.wait_child(shell), 0);
        let expected = if recorded {
            recorded_home
        } else {
            "unset".into()
        };
        assert_eq!(fs::read_to_string(b.join("seen")).unwrap().trim(), expected);
    }
}
