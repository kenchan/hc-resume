use crate::{
    harness::{argv, record_harness, Harness},
    now,
    store::Store,
    string, text,
};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        net::UnixStream,
        process::{CommandExt, ExitStatusExt},
    },
    process::Command,
    sync::atomic::{AtomicI32, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};

static STOP: AtomicI32 = AtomicI32::new(0);
const ATTEMPT_WINDOW_SECS: f64 = 30.0;
extern "C" fn stop(sig: i32) {
    STOP.store(sig, Ordering::SeqCst);
}
extern "C" fn noop(_: i32) {}
fn signal(sig: i32, handler: libc::sighandler_t) {
    unsafe {
        libc::signal(sig, handler);
    }
}
fn stopping() -> bool {
    STOP.load(Ordering::SeqCst) != 0
}
fn exit_by_signal() -> ! {
    let sig = STOP.load(Ordering::SeqCst);
    signal(sig, libc::SIG_DFL);
    unsafe {
        libc::raise(sig);
    }
    std::process::exit(128 + sig)
}
pub fn log(s: impl std::fmt::Display) {
    eprintln!("hc-resume: {s}");
}
/// Set by the recovery wrapper for the shell it becomes and the agent it
/// resumes: `<wrapper pid>-<nanoseconds>`, new for every terminal incarnation.
pub const ROOT_ENV: &str = "HC_RESUME_ROOT";
pub fn root_token() -> Option<String> {
    env::var(ROOT_ENV).ok().filter(|s| !s.is_empty())
}
/// The core ID the recovery wrapper found, so a prompt can find the record
/// without asking the core.
pub const CORE_ENV: &str = "HC_RESUME_CORE";
fn new_root_token() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos}", std::process::id())
}
fn token_pid(token: &str) -> Option<u32> {
    token.split_once('-')?.0.parse().ok()
}
fn pid(v: &Value) -> u32 {
    v.as_u64().and_then(|p| p.try_into().ok()).unwrap_or(0)
}
pub fn rpc(method: &str, params: Value) -> Result<Value> {
    let path =
        env::var_os("HC_TERMINAL_SOCKET").ok_or_else(|| anyhow!("not inside an hc terminal"))?;
    let mut socket = UnixStream::connect(path)?;
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    writeln!(
        socket,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
    )?;
    let mut line = String::new();
    BufReader::new(socket)
        .take(4 * 1024 * 1024)
        .read_line(&mut line)?;
    let reply: Value = serde_json::from_str(&line)?;
    if let Some(e) = reply.get("error") {
        bail!("{e}");
    }
    reply
        .get("result")
        .cloned()
        .ok_or_else(|| anyhow!("RPC result missing"))
}
pub fn core_id() -> Result<String> {
    Ok(text(&rpc("server.status", json!({}))?["core"], "id")?.to_owned())
}
pub struct Registration<'a> {
    pub terminal: &'a str,
    pub session: &'a str,
    pub transcript: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub hook: bool,
    /// The hook reports a newly started agent process, not a switch within one.
    pub fresh_start: bool,
    pub harness: Harness,
}
pub fn register(store: &Store, request: Registration<'_>) -> Result<()> {
    let Registration {
        terminal,
        session,
        transcript: supplied,
        cwd,
        hook,
        fresh_start,
        harness,
    } = request;
    // The record binds to the calling shell's root token, so it can only
    // describe the terminal it runs in.
    if env::var("HC_TERMINAL_ID").ok().as_deref() != Some(terminal) {
        bail!("can only record the terminal this runs in");
    }
    let agent_env = harness.capture_env();
    let (path, meta) = harness.transcript(&json!(agent_env), session, supplied, hook)?;
    let t = rpc("terminal.get", json!({"terminal":terminal}))?;
    if t["state"] != "live" || t["keep"] != true {
        bail!("requires a live kept terminal");
    }
    let core = core_id()?;
    let cwd = fs::canonicalize(
        cwd.filter(|s| !s.is_empty())
            .or(meta["cwd"].as_str())
            .ok_or_else(|| anyhow!("missing working directory"))?,
    )?;
    if !cwd.is_dir() {
        bail!("working directory is missing");
    }
    let root = json!(root_token());
    let _lock = store.lock()?;
    let old = store
        .read(&core, terminal)?
        .filter(|r| r["created_ms"] == t["created_ms"])
        .unwrap_or(json!({}));
    // An agent this record still owns: same shell incarnation, no exit seen yet.
    let owner = matches!(old["status"].as_str(), Some("active" | "attempting"))
        && record_harness(&old).ok() == Some(harness)
        && old["root"] == root
        && old["agent_exit"].is_null();
    // The recovery wrapper supervises the resumed agent, so it stays the
    // terminal's foreground process instead of the agent.
    let resumed = owner && t["foreground"]["pid"] == t["pid"] && !root.is_null();
    let foreground = argv(&t["foreground"]["argv"]);
    let executable = if harness.matches(&foreground) {
        harness.executable(&foreground)
    } else if hook && resumed {
        old["executable"].as_str().map(str::to_owned)
    } else {
        bail!("foreground is not {}", harness.name());
    }
    .ok_or_else(|| anyhow!("{} executable not found", harness.name()))?;
    // A print-mode agent run by the owner's own tools starts a new process in
    // the same terminal while the owner stays in the foreground; only the
    // owner may switch conversations. A new foreground process replaces it.
    if hook
        && fresh_start
        && owner
        && old["foreground"] == t["foreground"]["pid"]
        && old["session"] != session
    {
        bail!("another {} owns this terminal; ignored", harness.name());
    }
    // Only the resumed agent's own start hook, inside the attempt window, keeps
    // the claim; a later registration (e.g. a manual resume after a failed
    // attempt) must become active again, as nothing else promotes it.
    let attempt = old["status"] == "attempting"
        && old["session"] == session
        && record_harness(&old).ok() == Some(harness)
        && !root.is_null()
        && old["attempt_root"] == root
        && now() - old["attempt_at"].as_f64().unwrap_or(0.0) < ATTEMPT_WINDOW_SECS;
    let mut r = json!({"version":3,"program":harness.name(),"core_id":core,"terminal":terminal,"created_ms":t["created_ms"],"session":session,"executable":executable,"transcript":path,"cwd":cwd,"root":root,"foreground":t["foreground"]["pid"],"status":if attempt {"attempting"} else {"active"},"updated":now()});
    if !agent_env.is_empty() {
        r["env"] = json!(agent_env);
    }
    if attempt {
        for key in ["attempt_root", "attempt_at"] {
            r[key] = old[key].clone();
        }
    }
    store.save(&r)?;
    log(format!("{terminal}: recorded {} {session}", harness.name()));
    Ok(())
}
pub fn hook(store: &Store, harness: Harness) -> Result<()> {
    let payload: Value = serde_json::from_reader(std::io::stdin().lock().take(4 * 1024 * 1024))?;
    let Ok(terminal) = env::var("HC_TERMINAL_ID") else {
        return Ok(());
    };
    if !harness.accepts_hook(&payload, env::var("CODEX_THREAD_ID").ok().as_deref()) {
        return Ok(());
    }
    let session = text(&payload, "session_id")?;
    for attempt in 0..4 {
        match register(
            store,
            Registration {
                terminal: &terminal,
                session,
                transcript: payload["transcript_path"].as_str(),
                cwd: payload["cwd"].as_str(),
                hook: true,
                fresh_start: harness.fresh_start(&payload),
                harness,
            },
        ) {
            Ok(()) => return Ok(()),
            Err(e) if attempt == 3 => log(format!("hook skipped: {e}")),
            Err(_) => sleep(Duration::from_millis(300)),
        }
    }
    Ok(())
}
/// May the recovery wrapper that hc started as terminal `t`'s root resume `r`?
/// A wrapper only starts when hc creates the terminal or replaces a lost
/// program, and a new terminal never matches a record's `created_ms`.
pub fn recovery_eligible(r: &Value, t: &Value, identity: &Value) -> bool {
    r["status"] == "active"
        && !identity.is_null()
        && &r["core_id"] == identity
        && !t["created_ms"].is_null()
        && r["created_ms"] == t["created_ms"]
        && t["keep"] == true
        && t["state"] == "live"
}
pub fn close_record(store: &Store, r: &mut Value, reason: &str) -> Result<()> {
    // Called under the store lock. A stop may arrive while a probe/lock waits.
    if stopping() {
        return Ok(());
    }
    r["status"] = json!("closed");
    r["closed_reason"] = json!(reason);
    r["updated"] = json!(now());
    store.save(r)?;
    log(format!("{}: closed ({reason})", string(r, "terminal")));
    Ok(())
}
/// Pure decision for a prompt of the shell `root` after its foreground command
/// ended. Only exit status 0 is evidence of a deliberate exit; any other status
/// is remembered so later successful commands in the same shell cannot close it.
pub fn settle_record(r: &mut Value, root: &str, status: i32) -> Option<&'static str> {
    if r["status"] != "active" || r["root"] != root || !r["agent_exit"].is_null() {
        return None;
    }
    if status == 0 {
        return Some("agent exited with status 0");
    }
    r["agent_exit"] = json!(status);
    None
}
/// Called from the prompt hook installed by `init`. Only the terminal's root
/// shell settles: the wrapper became that shell, so its PID is in the token,
/// and an interactive shell beneath a live agent inherits the token too.
pub fn settle(store: &Store, status: i32) -> Result<()> {
    let Ok(terminal) = env::var("HC_TERMINAL_ID") else {
        return Ok(());
    };
    let Some(root) = root_token() else {
        return Ok(());
    };
    if token_pid(&root) != Some(std::os::unix::process::parent_id()) {
        return Ok(());
    }
    // The wrapper's own lookup can fail at startup; asking again keeps this
    // shell able to settle.
    let core = match env::var(CORE_ENV) {
        Ok(core) => core,
        Err(_) => core_id()?,
    };
    if store
        .path(&core, &terminal)
        .map(|p| !p.exists())
        .unwrap_or(true)
    {
        return Ok(());
    }
    let _lock = store.lock()?;
    let Some(mut r) = store.read(&core, &terminal)? else {
        return Ok(());
    };
    let before = r.clone();
    if let Some(reason) = settle_record(&mut r, &root, status) {
        close_record(store, &mut r, reason)?;
    } else if r != before {
        r["updated"] = json!(now());
        store.save(&r)?;
    }
    Ok(())
}
fn select(store: &Store, terminal: &str, root: &str) -> Result<Option<Value>> {
    if terminal.is_empty() || env::var_os("HC_TERMINAL_SOCKET").is_none() {
        return Ok(None);
    }
    let mut published = None;
    for _ in 0..30 {
        if stopping() {
            return Ok(None);
        }
        if let Ok(t) = rpc("terminal.get", json!({"terminal":terminal})) {
            if pid(&t["pid"]) == std::process::id() {
                published = Some(t);
                break;
            }
        }
        sleep(Duration::from_millis(100));
    }
    let t = published.ok_or_else(|| anyhow!("core has not published this recovery shell"))?;
    let core = core_id()?;
    env::set_var(CORE_ENV, &core);
    let _lock = store.lock()?;
    // A stop that arrived while the lock waited must not consume the attempt.
    if stopping() {
        return Ok(None);
    }
    let Some(mut r) = store.read(&core, terminal)? else {
        return Ok(None);
    };
    if !recovery_eligible(&r, &t, &json!(core)) {
        return Ok(None);
    }
    let harness = record_harness(&r)?;
    harness.resume(text(&r, "executable")?, text(&r, "session")?)?;
    harness.transcript(
        &r["env"],
        text(&r, "session")?,
        Some(text(&r, "transcript")?),
        false,
    )?;
    r["status"] = json!("attempting");
    r["attempt_root"] = json!(root);
    r["attempt_at"] = json!(now());
    r["root"] = json!(root);
    r["foreground"] = t["pid"].clone();
    // The previous agent's exit belongs to the shell that saw it; the resumed
    // agent is a new owner whose hooks and switches must be accepted.
    r.as_object_mut().unwrap().remove("agent_exit");
    store.save(&r)?;
    Ok(Some(r))
}
fn run_selected(store: &Store, terminal: &str, selected: &Value) -> Result<()> {
    env::set_current_dir(text(selected, "cwd")?)?;
    let harness = record_harness(selected)?;
    let args = harness.resume(text(selected, "executable")?, text(selected, "session")?)?;
    log(format!(
        "{terminal}: resuming {} {}",
        harness.name(),
        string(selected, "session")
    ));
    let mut command = Command::new(&args[0]);
    command.args(&args[1..]).env_remove("CODEX_THREAD_ID");
    // Only the harness's own variables, set exactly as the agent first saw
    // them: one the wrapper inherits would give the agent another login.
    for key in harness.recorded_env() {
        match selected["env"][key].as_str() {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    let mut child = command.spawn()?;
    let started = Instant::now();
    let mut last_error = String::new();
    let mut next_update = Duration::ZERO;
    let status = loop {
        if stopping() {
            unsafe {
                libc::kill(child.id() as i32, libc::SIGTERM);
            }
            exit_by_signal();
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                // Never replace the supervisor with a shell while its child lives.
                let _ = child.kill();
                child.wait()?;
                return Err(e.into());
            }
        }
        if started.elapsed() >= next_update {
            let update = (|| -> Result<()> {
                let _lock = store.lock()?;
                if let Some(mut r) = store.read(text(selected, "core_id")?, terminal)? {
                    if r["root"] == selected["root"]
                        && r["status"] == "attempting"
                        && started.elapsed().as_secs_f64() >= ATTEMPT_WINDOW_SECS
                    {
                        r["status"] = json!("active");
                        store.save(&r)?;
                    }
                }
                Ok(())
            })();
            match update {
                Ok(()) => last_error.clear(),
                Err(e) => {
                    let message = e.to_string();
                    if message != last_error {
                        log(format!(
                            "record update failed; continuing supervision: {message}"
                        ));
                        last_error = message;
                    }
                }
            }
            next_update = started.elapsed() + Duration::from_secs(5);
        }
        sleep(Duration::from_millis(500));
    };
    if stopping() {
        return Ok(());
    }
    let _lock = store.lock()?;
    if let Some(mut r) = store.read(text(selected, "core_id")?, terminal)? {
        if r["root"] != selected["root"] || r["status"] == "closed" {
            return Ok(());
        }
        if status.success() {
            close_record(store, &mut r, "resumed agent exited with status 0")?;
        } else {
            // The user's shell replaces this process next; its first prompt
            // must not treat this exit as settled by a later success. An exit
            // within the attempt window stays "attempting" so it is not retried.
            r["agent_exit"] = json!(status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)));
            r["updated"] = json!(now());
            store.save(&r)?;
            log(format!(
                "{terminal}: resumed agent ended ({status}); record kept"
            ));
        }
    }
    Ok(())
}
/// The shell hc would start without hc-resume: `SHELL`, else the login shell.
fn user_shell() -> String {
    if let Some(shell) = env::var("SHELL").ok().filter(|s| !s.is_empty()) {
        return shell;
    }
    // SAFETY: getpwuid returns null or a record valid until the next call,
    // copied out immediately.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if !pw.is_null() && !(*pw).pw_shell.is_null() {
            let shell = std::ffi::CStr::from_ptr((*pw).pw_shell).to_string_lossy();
            if !shell.is_empty() {
                return shell.into_owned();
            }
        }
    }
    "/bin/sh".into()
}
pub fn shell(store: &Store) -> Result<()> {
    signal(libc::SIGTERM, stop as *const () as libc::sighandler_t);
    signal(libc::SIGHUP, stop as *const () as libc::sighandler_t);
    signal(libc::SIGINT, noop as *const () as libc::sighandler_t);
    signal(libc::SIGQUIT, noop as *const () as libc::sighandler_t);
    let root = new_root_token();
    env::set_var(ROOT_ENV, &root);
    env::remove_var(CORE_ENV);
    let mut shell = user_shell();
    // Recovery changes into the recorded working directory, so resolve a
    // relative shell path against the terminal's own directory first.
    if shell.contains('/') {
        shell = std::path::absolute(&shell)?.to_string_lossy().into_owned();
    }
    let terminal = env::var("HC_TERMINAL_ID").unwrap_or_default();
    let result = select(store, &terminal, &root).and_then(|r| match r {
        Some(r) if !stopping() => run_selected(store, &terminal, &r),
        _ => Ok(()),
    });
    if let Err(e) = result {
        log(format!("recovery skipped: {e}"));
    }
    if stopping() {
        exit_by_signal();
    }
    for s in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT] {
        signal(s, libc::SIG_DFL);
    }
    Err(Command::new(&shell).exec().into())
}
