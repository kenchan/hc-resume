//! Real hc recovery in private cores; agents are simulated, hooks and shells
//! are real. Run with `HC_BIN=/path/to/hc make integration`; these tests never
//! touch the user's core, records or agent settings.
use hc_resume::{harness::which, install::shell_quote, store::Store};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn resume_bin() -> String {
    std::env::var("HC_RESUME_BIN")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_hc-resume").into())
}

fn sleep(secs: f64) {
    thread::sleep(Duration::from_secs_f64(secs));
}

fn wait_for(what: &str, secs: u64, mut cond: impl FnMut() -> bool, context: impl Fn() -> String) {
    let until = Instant::now() + Duration::from_secs(secs);
    while !cond() {
        assert!(Instant::now() < until, "timed out: {what}; {}", context());
        sleep(0.1);
    }
}

fn executable(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn compile(source: &str, out: &Path) {
    let c = out.with_extension("c");
    fs::write(&c, source).unwrap();
    assert!(Command::new("cc")
        .arg(&c)
        .arg("-o")
        .arg(out)
        .status()
        .unwrap()
        .success());
}

/// `{}` for a missing file; anything unreadable or malformed fails the test.
fn read_json(path: &Path) -> Value {
    match fs::read_to_string(path) {
        Ok(s) => serde_json::from_str(&s).unwrap(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => panic!("{}: {e}", path.display()),
    }
}

fn events(base: &Path) -> Vec<Value> {
    fs::read_to_string(base.join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// A private herdr-core with its own config, state, runtime dir and socket.
/// Dropping it kills the named terminals and stops the server.
struct Core {
    hc: String,
    base: PathBuf,
    env: Vec<(String, String)>,
    names: Vec<String>,
    _dir: tempfile::TempDir,
}

impl Core {
    fn new(prefix: &str, shell: &[String]) -> Self {
        let hc = std::env::var("HC_BIN").expect("HC_BIN must name the hc binary to test against");
        let dir = tempfile::Builder::new().prefix(prefix).tempdir().unwrap();
        let base = dir.path().to_path_buf();
        let p = |rel: &str| base.join(rel).display().to_string();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(base.join("runtime"))
            .unwrap();
        fs::create_dir_all(base.join("config/herdr-core")).unwrap();
        fs::create_dir(base.join("records")).unwrap();
        fs::write(
            base.join("config/herdr-core/config.toml"),
            format!("shell = {}\n", json!(shell)),
        )
        .unwrap();
        let env = vec![
            ("XDG_CONFIG_HOME".into(), p("config")),
            ("XDG_STATE_HOME".into(), p("state")),
            ("XDG_RUNTIME_DIR".into(), p("runtime")),
            ("HC_SOCKET".into(), p("core.sock")),
            ("HC_RESUME_STATE".into(), p("records")),
            // The shell hc-resume opens; also keeps the user's shell out.
            ("SHELL".into(), "/bin/bash".into()),
        ];
        Core {
            hc,
            base,
            env,
            names: Vec::new(),
            _dir: dir,
        }
    }

    fn env(&mut self, key: &str, value: impl Into<String>) {
        self.env.push((key.into(), value.into()));
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        for (key, _) in std::env::vars() {
            if ["HC_", "CODEX_", "CLAUDE_"]
                .iter()
                .any(|p| key.starts_with(p))
            {
                cmd.env_remove(key);
            }
        }
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)));
        cmd
    }

    fn try_hc(&self, args: &[&str]) -> Result<String, String> {
        let mut child = self
            .command(&self.hc)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > until {
                let _ = child.kill();
                break;
            }
            sleep(0.05);
        }
        let out = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if out.status.success() {
            Ok(stdout)
        } else {
            Err(format!(
                "hc {args:?}: {} {stdout}",
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }

    fn hc(&self, args: &[&str]) -> String {
        self.try_hc(args).unwrap()
    }

    fn get(&self, terminal: &str) -> Value {
        serde_json::from_str(&self.hc(&["get", terminal])).unwrap()
    }

    fn foreground(&self, terminal: &str) -> Option<String> {
        self.get(terminal)["foreground"]["name"]
            .as_str()
            .map(Into::into)
    }

    fn run(&mut self, name: &str, args: &[&str]) -> Value {
        let mut argv = vec!["run", "--bg", "--name", name];
        argv.extend(args);
        self.hc(&argv);
        self.names.push(name.into());
        self.get(name)
    }

    fn restart(&self) {
        self.hc(&["server", "stop"]);
        sleep(0.5);
        self.hc(&["server", "start"]);
    }

    fn core_id(&self) -> String {
        let status: Value = serde_json::from_str(&self.hc(&["server", "status"])).unwrap();
        status["core"]["id"].as_str().unwrap().into()
    }

    fn record_path(&self, terminal: &str) -> PathBuf {
        self.base
            .join(format!("records/{}/{terminal}.json", self.core_id()))
    }

    fn record(&self, terminal: &str) -> Value {
        read_json(&self.record_path(terminal))
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        for name in &self.names {
            let _ = self.try_hc(&["kill", name]);
        }
        let _ = self.try_hc(&["server", "stop"]);
    }
}

const SID: &str = "11111111-1111-1111-1111-111111111111";

/// A recorded conversation resumes with its exact argv after the core
/// restarts, Ctrl+C reaches the agent but not the wrapper, a normal exit
/// closes the record, and a closed record is never resumed again.
fn recovers_exact_session_once(program: &str) {
    let resume = resume_bin();
    let mut core = Core::new("hc-resume-integration-", &[resume, "shell".into()]);
    let base = core.base.clone();
    let marker = base.join("resumed.jsonl");
    let fake = base.join(program);
    executable(
        &fake,
        &format!(
            "#!/bin/sh\ntrap '' INT\nargs=; for a; do args=\"$args${{args:+,}}\\\"$a\\\"\"; done\n\
             echo \"[$args]\" >> {}\nsleep 2\n",
            shell_quote(&marker.display().to_string())
        ),
    );
    let codex_home = base.join("codex-home");
    let claude_project = base.join("claude-home/projects/-test");
    fs::create_dir_all(codex_home.join("sessions")).unwrap();
    fs::create_dir_all(&claude_project).unwrap();
    let transcript = if program == "claude" {
        let t = claude_project.join(format!("{SID}.jsonl"));
        fs::write(
            &t,
            json!({"sessionId":SID,"cwd":base,"type":"user","isSidechain":false}).to_string()
                + "\n",
        )
        .unwrap();
        t
    } else {
        let t = codex_home.join(format!("sessions/rollout-{SID}.jsonl"));
        fs::write(
            &t,
            json!({"type":"session_meta","payload":{"id":SID,"source":"cli","cwd":base}})
                .to_string()
                + "\n",
        )
        .unwrap();
        t
    };
    let agent_env = if program == "claude" {
        json!({"CLAUDE_CONFIG_DIR": base.join("claude-home")})
    } else {
        json!({"CODEX_HOME": codex_home})
    };

    core.hc(&["server", "start"]);
    let t = core.run("recovery-test", &["--keep"]);
    let address = t["address"].as_str().unwrap().to_string();
    wait_for(
        "wrapper hands over to bash",
        10,
        || core.foreground(&address).as_deref() == Some("bash"),
        String::new,
    );
    let core_id = core.core_id();
    let store = Store {
        dir: base.join("records"),
    };
    {
        let _lock = store.lock().unwrap();
        store
            .save(&json!({
                "version": 3, "program": program, "terminal": address, "status": "active",
                "core_id": core_id, "created_ms": t["created_ms"], "root": null,
                "session": SID, "cwd": base, "transcript": transcript, "env": agent_env,
                "executable": fake,
            }))
            .unwrap();
    }
    core.restart();
    wait_for("agent resumed", 10, || marker.exists(), String::new);
    core.hc(&["keys", &address, "ctrl+c"]);
    wait_for(
        "normal exit closed the record",
        10,
        || store.read(&core_id, &address).unwrap().unwrap()["status"] == "closed",
        String::new,
    );
    let expected: Vec<&str> = if program == "claude" {
        vec!["--resume", SID]
    } else {
        vec!["--no-daemon", "resume", SID]
    };
    let calls = fs::read_to_string(&marker).unwrap();
    let first: Vec<String> = serde_json::from_str(calls.lines().next().unwrap()).unwrap();
    assert_eq!(first, expected);
    let restored = core.get(&address);
    assert_eq!(restored["created_ms"], t["created_ms"]);
    assert_eq!(restored["state"], "live");

    core.restart();
    sleep(3.0);
    assert_eq!(
        fs::read_to_string(&marker).unwrap().lines().count(),
        1,
        "session resumed twice"
    );
}

#[test]
#[ignore = "needs HC_BIN; run with make integration"]
fn codex_recovers_exact_session_once() {
    recovers_exact_session_once("codex");
}

#[test]
#[ignore = "needs HC_BIN; run with make integration"]
fn claude_recovers_exact_session_once() {
    recovers_exact_session_once("claude");
}

/// Node from PATH as an absolute path, which the launchers below exec.
fn node() -> String {
    which("node").expect("integration tests need node on PATH")
}

/// The native Claude launcher: runs the fixture helper as its child and
/// reports the helper's exit like a shell would.
const NATIVE: &str = r#"
#include <stdlib.h>
#include <unistd.h>
#include <sys/wait.h>
int main(int argc, char **argv) {
    char **args = calloc(argc + 3, sizeof(char *));
    args[0] = getenv("CLAUDE_FIXTURE_NODE");
    args[1] = getenv("CLAUDE_FIXTURE_HELPER");
    for (int i = 1; i < argc; ++i) args[i + 1] = argv[i];
    pid_t child = fork();
    if (child == 0) { execv(args[0], args); _exit(127); }
    int status;
    if (waitpid(child, &status, 0) < 0) return 126;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}
"#;

/// Simulated Claude: runs the configured SessionStart hook with the documented
/// JSON, starts a nested agent, and switches conversation on request.
const CLAUDE_HELPER: &str = r#"
const fs = require('fs'), path = require('path'), { spawnSync } = require('child_process');
const base = process.env.CLAUDE_FIXTURE_BASE;
const args = process.argv.slice(2);
const terminal = process.env.HC_TERMINAL_ID;
const resuming = args.includes('--resume');
let sid = args[args.indexOf(resuming ? '--resume' : '--session-id') + 1];
const settings = JSON.parse(fs.readFileSync(path.join(base, 'settings.json')));
const command = settings.hooks.SessionStart.flatMap(g => g.hooks)
  .find(h => h.command.includes('hook --agent claude')).command;

// POSIX shell words, as produced by shell quoting: bare words and '...' parts.
function words(s) {
  return s.match(/(?:[^\s']+|'[^']*')+/g).map(w => w.replace(/'([^']*)'/g, '$1'));
}
function event(kind, data = {}) {
  fs.appendFileSync(path.join(base, 'events.jsonl'),
    JSON.stringify({ kind, terminal, ...data }) + '\n', { mode: 0o600 });
}
function start(sid, source) {
  const transcript = path.join(base, 'claude/projects/-test', `${sid}.jsonl`);
  const payload = { hook_event_name: 'SessionStart', session_id: sid, transcript_path: transcript,
                    cwd: base, source, model: 'fixture' };
  const [cmd, ...rest] = words(command);
  const p = spawnSync(cmd, rest, { input: JSON.stringify(payload), encoding: 'utf8', timeout: 5000 });
  event('hook', { session: sid, source, code: p.status, stdout: p.stdout, stderr: p.stderr });
  fs.writeFileSync(transcript, JSON.stringify({ type: 'user', sessionId: sid, cwd: base, isSidechain: false }) + '\n');
}

start(sid, resuming ? 'resume' : 'startup');
if (args.includes('--nested')) process.exit(0);
if (resuming) {
  event('resume', { session: sid, argv: args });
} else {
  // A second agent under this process inherits HC_TERMINAL_ID; it must NOT
  // overwrite the actual foreground session.
  const nested = spawnSync(path.join(base, 'claude-bin/claude'),
    ['--nested', '--session-id', '99999999-9999-4999-8999-999999999999'], { stdio: 'inherit', timeout: 8000 });
  event('nested_finished', { code: nested.status });
}
const timer = setInterval(() => {
  if (fs.existsSync(path.join(base, `exit-${terminal}`))) return clearInterval(timer);
  const sw = path.join(base, `switch-${terminal}`);
  if (fs.existsSync(sw)) {
    sid = fs.readFileSync(sw, 'utf8').trim();
    fs.unlinkSync(sw);
    start(sid, 'resume');
    event('switched', { session: sid });
  }
}, 100);
"#;

fn kind_count(base: &Path, kind: &str) -> usize {
    events(base).iter().filter(|e| e["kind"] == kind).count()
}

/// Real hook subprocesses and stdin JSON under native and npm launchers;
/// nested, print and non-kept sessions are excluded; a conversation switch
/// is followed; recovery resumes exact IDs once, through the wrapper's hooks.
#[test]
#[ignore = "needs HC_BIN; run with make integration"]
fn claude_hooks_record_and_recover_exact_sessions() {
    let resume = resume_bin();
    let mut core = Core::new("hc-claude-hook-", &[resume.clone(), "shell".into()]);
    let base = core.base.clone();
    fs::create_dir_all(base.join("claude/projects/-test")).unwrap();
    fs::create_dir(base.join("claude-bin")).unwrap();
    let helper = base.join("helper.js");
    fs::write(&helper, CLAUDE_HELPER).unwrap();
    let native = base.join("claude-bin/claude");
    compile(NATIVE, &native);
    let cli = base.join("node_modules/@anthropic-ai/claude-code/cli.js");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(
        &cli,
        "const p = require('child_process').spawn(process.execPath, [process.env.CLAUDE_FIXTURE_HELPER, ...process.argv.slice(2)], { stdio: 'inherit' });\n\
         p.on('exit', code => process.exit(code ?? 1));\n",
    )
    .unwrap();
    // Self-contained hook configuration: never read the user's Claude settings.
    let command = format!("{} hook --agent claude", shell_quote(&resume));
    fs::write(
        base.join("settings.json"),
        json!({"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":command,"timeout":5}]}]}}).to_string(),
    )
    .unwrap();
    // The npm launcher is recorded as `claude` from PATH, which must find
    // the fixture rather than a real installation.
    core.env(
        "PATH",
        format!(
            "{}:/usr/bin:/bin:/usr/sbin:/sbin",
            base.join("claude-bin").display()
        ),
    );
    core.env(
        "CLAUDE_CONFIG_DIR",
        base.join("claude").display().to_string(),
    );
    core.env("CLAUDE_FIXTURE_BASE", base.display().to_string());
    core.env("CLAUDE_FIXTURE_HELPER", helper.display().to_string());
    let (native, cli, node) = (
        native.display().to_string(),
        cli.display().to_string(),
        node(),
    );
    core.env("CLAUDE_FIXTURE_NODE", node.clone());
    let log = || format!("events={:?}", events(&base));

    core.hc(&["server", "start"]);
    let mut terminals = Vec::new();
    for (name, cmd, keep, sid) in [
        (
            "native",
            vec![native.as_str()],
            true,
            "11111111-1111-4111-8111-111111111111",
        ),
        (
            "npm",
            vec![node.as_str(), cli.as_str()],
            true,
            "33333333-3333-4333-8333-333333333333",
        ),
        (
            "print",
            vec![native.as_str(), "-p"],
            true,
            "44444444-4444-4444-8444-444444444444",
        ),
        (
            "not-kept",
            vec![native.as_str()],
            false,
            "55555555-5555-4555-8555-555555555555",
        ),
    ] {
        let mut args = vec!["--no-parent"];
        if keep {
            args.push("--keep");
        }
        args.push("--");
        args.extend(cmd);
        args.extend(["--session-id", sid]);
        let t = core.run(name, &args);
        terminals.push((name, t["address"].as_str().unwrap().to_string(), sid));
    }
    wait_for(
        "every fixture ran its nested agent",
        15,
        || kind_count(&base, "nested_finished") == 4,
        log,
    );
    for (name, address, sid) in &terminals {
        let rec = core.record(address);
        if ["native", "npm"].contains(name) {
            assert_eq!(rec["session"], *sid, "{name}: {rec} {}", log());
            assert_eq!(
                (&rec["program"], &rec["status"], &rec["executable"]),
                (&json!("claude"), &json!("active"), &json!(native))
            );
        } else {
            assert!(
                !core.record_path(address).exists(),
                "{name} must not be recorded: {rec}"
            );
        }
    }

    // /resume inside the same process updates the saved ID.
    let native_tid = &terminals[0].1;
    let switched = "22222222-2222-4222-8222-222222222222";
    fs::write(base.join(format!("switch-{native_tid}")), switched).unwrap();
    wait_for(
        "session switch recorded",
        15,
        || core.record(native_tid)["session"] == switched,
        log,
    );
    // Remove the excluded fixtures so they cannot interfere with recovery.
    core.hc(&["kill", "print"]);
    core.hc(&["kill", "not-kept"]);
    core.restart();
    wait_for(
        "both sessions resumed",
        15,
        || kind_count(&base, "resume") == 2,
        log,
    );
    let all = events(&base);
    let resumed: Vec<_> = all.iter().filter(|e| e["kind"] == "resume").collect();
    let mut sessions: Vec<_> = resumed
        .iter()
        .map(|e| e["session"].as_str().unwrap())
        .collect();
    sessions.sort();
    assert_eq!(sessions, [switched, terminals[1].2], "{}", log());
    for e in &resumed {
        assert_eq!(e["argv"], json!(["--resume", e["session"]]));
        // The hook ran beneath the real recovery wrapper, not only the initial CLI.
        assert!(
            all.iter().any(|x| x["kind"] == "hook"
                && x["source"] == "resume"
                && x["terminal"] == e["terminal"]
                && x["stderr"]
                    .as_str()
                    .unwrap_or("")
                    .contains("recorded claude")),
            "{}",
            log()
        );
        fs::write(
            base.join(format!("exit-{}", e["terminal"].as_str().unwrap())),
            "",
        )
        .unwrap();
    }
    wait_for(
        "resumed exits closed",
        15,
        || {
            resumed
                .iter()
                .all(|e| core.record(e["terminal"].as_str().unwrap())["status"] == "closed")
        },
        log,
    );
    core.restart();
    sleep(2.0);
    assert_eq!(
        kind_count(&base, "resume"),
        2,
        "a closed session was resumed again"
    );
    assert!(events(&base)
        .iter()
        .filter(|e| e["kind"] == "hook")
        .all(|e| e["stdout"] == ""));
}

/// Simulated Claude for the prompt-hook test: registers through the hook and
/// waits until told to exit, or is killed.
const PROMPT_HELPER: &str = r#"
const fs = require('fs'), path = require('path'), { spawnSync } = require('child_process');
const base = process.env.CLAUDE_FIXTURE_BASE;
const args = process.argv.slice(2);
const resuming = args.includes('--resume');
const sid = args[args.indexOf(resuming ? '--resume' : '--session-id') + 1];
const transcript = path.join(base, 'claude/projects/-test', `${sid}.jsonl`);
const [cmd, ...rest] = JSON.parse(process.env.HOOK_ARGV);
spawnSync(cmd, rest, { timeout: 10000, stdio: ['pipe', 'inherit', 'inherit'], input: JSON.stringify({
  hook_event_name: 'SessionStart', session_id: sid, transcript_path: transcript, cwd: base,
  source: resuming ? 'resume' : 'startup' }) });
fs.writeFileSync(transcript, JSON.stringify({ type: 'user', sessionId: sid, cwd: base, isSidechain: false }) + '\n');
fs.writeFileSync(path.join(base, `pid-${sid}`), String(process.pid));
fs.appendFileSync(path.join(base, 'events.jsonl'),
  JSON.stringify({ kind: resuming ? 'resume' : 'start', session: sid }) + '\n');
const timer = setInterval(() => {
  if (fs.existsSync(path.join(base, `exit-${sid}`))) clearInterval(timer);
}, 100);
"#;

const DELIBERATE: &str = "11111111-1111-4111-8111-111111111111";
const SIGNALED: &str = "22222222-2222-4222-8222-222222222222";

/// Kept terminals run the wrapper and bash with the `init` snippet: status 0
/// closes a record, a signaled agent keeps its record after a later success,
/// and only that conversation is resumed after a core restart.
#[test]
#[ignore = "needs HC_BIN; run with make integration"]
fn real_prompt_hook_settles_only_deliberate_exits() {
    let resume = resume_bin();
    let mut core = Core::new("hc-prompt-hook-", &[resume.clone(), "shell".into()]);
    let base = core.base.clone();
    fs::create_dir_all(base.join("claude/projects/-test")).unwrap();
    fs::create_dir(base.join("bin")).unwrap();
    let helper = base.join("helper.js");
    fs::write(&helper, PROMPT_HELPER).unwrap();
    let native = base.join("bin/claude");
    compile(NATIVE, &native);
    let rc = base.join("bashrc");
    fs::write(
        &rc,
        format!(
            "eval \"$({} init bash --no-codex)\"\n",
            shell_quote(&resume)
        ),
    )
    .unwrap();
    let shell = base.join("shell");
    executable(
        &shell,
        &format!(
            "#!/bin/sh\n[ $# -gt 0 ] && exec /bin/bash \"$@\"\nexec /bin/bash --rcfile {} -i\n",
            shell_quote(&rc.display().to_string())
        ),
    );
    core.env("SHELL", shell.display().to_string());
    // Without a real claude, so a command typed by name finds only the fixture.
    core.env(
        "PATH",
        format!(
            "{}:/usr/bin:/bin:/usr/sbin:/sbin",
            base.join("bin").display()
        ),
    );
    core.env(
        "CLAUDE_CONFIG_DIR",
        base.join("claude").display().to_string(),
    );
    core.env("CLAUDE_FIXTURE_BASE", base.display().to_string());
    core.env("CLAUDE_FIXTURE_HELPER", helper.display().to_string());
    core.env("CLAUDE_FIXTURE_NODE", node());
    core.env(
        "HOOK_ARGV",
        json!([resume, "hook", "--agent", "claude"]).to_string(),
    );
    let log = || format!("events={:?}", events(&base));
    let exit = |sid: &str| fs::write(base.join(format!("exit-{sid}")), "").unwrap();

    core.hc(&["server", "start"]);
    let mut tids = Vec::new();
    let native_path = native.display().to_string();
    // Typed by path and by name: either way the record holds the full path
    // as the hook sees it, from hc's foreground argv and the agent's PATH.
    for (name, sid, command) in [
        ("deliberate", DELIBERATE, native_path.as_str()),
        ("signaled", SIGNALED, "claude"),
    ] {
        let address = core.run(name, &["--keep", "--no-parent"])["address"]
            .as_str()
            .unwrap()
            .to_string();
        wait_for(
            &format!("{name} shell"),
            15,
            || core.foreground(name).as_deref() == Some("bash"),
            log,
        );
        core.hc(&["send", name, &format!("{command} --session-id {sid}")]);
        wait_for(
            &format!("{name} recorded"),
            15,
            || core.record(&address)["session"] == sid,
            log,
        );
        let rec = core.record(&address);
        assert_eq!(
            (&rec["status"], &rec["executable"]),
            (&json!("active"), &json!(native_path)),
            "{name}"
        );
        tids.push(address);
    }
    let (deliberate, signaled) = (&tids[0], &tids[1]);

    exit(DELIBERATE);
    wait_for(
        "deliberate exit closed",
        15,
        || core.record(deliberate)["status"] == "closed",
        log,
    );
    let pid: i32 = fs::read_to_string(base.join(format!("pid-{SIGNALED}")))
        .unwrap()
        .parse()
        .unwrap();
    unsafe { libc::kill(pid, libc::SIGTERM) };
    wait_for(
        "signal remembered",
        15,
        || core.record(signaled)["agent_exit"] == 143,
        log,
    );
    core.hc(&["send", "signaled", "true"]);
    sleep(1.0);
    assert_eq!(
        core.record(signaled)["status"],
        "active",
        "{}",
        core.record(signaled)
    );

    core.restart();
    wait_for(
        "resume after restart",
        15,
        || kind_count(&base, "resume") > 0,
        log,
    );
    sleep(2.0);
    let resumed: Vec<_> = events(&base)
        .into_iter()
        .filter(|e| e["kind"] == "resume")
        .map(|e| e["session"].clone())
        .collect();
    assert_eq!(resumed, [SIGNALED], "{}", log());
    assert_eq!(core.record(signaled)["executable"], json!(native_path));
    exit(SIGNALED);
    wait_for(
        "resumed exit closed",
        15,
        || core.record(signaled)["status"] == "closed",
        log,
    );
}
