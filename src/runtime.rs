use crate::{
    harness::{argv, basename, record_harness, resolve_missing, Harness},
    now, read_json,
    store::Store,
    string, text,
};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicI32, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};

static STOP: AtomicI32 = AtomicI32::new(0);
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
pub fn boot_id() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/boot_id")?
        .trim()
        .into())
}
pub fn proc_stat(pid: u32) -> Option<(u32, String)> {
    let raw = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<_> = raw.rsplit_once(')')?.1.split_whitespace().collect();
    Some((fields.get(1)?.parse().ok()?, fields.get(19)?.to_string()))
}
pub fn fingerprint(pid: u32) -> Option<String> {
    proc_stat(pid).map(|p| format!("{pid}:{}", p.1))
}
fn pid(v: &Value) -> u32 {
    v.as_u64().and_then(|p| p.try_into().ok()).unwrap_or(0)
}
fn agent_alive(r: &Value) -> bool {
    let a = string(r, "agent");
    let id = a
        .split(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    fingerprint(id).is_some_and(|f| f == a)
}
fn process_argv(pid: u32) -> Vec<String> {
    fs::read(format!("/proc/{pid}/cmdline"))
        .unwrap_or_default()
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| String::from_utf8(s.to_vec()).ok())
        .collect()
}
pub fn is_ancestor(ancestor: u32, mut child: u32) -> bool {
    for _ in 0..64 {
        if child == ancestor {
            return true;
        }
        match proc_stat(child) {
            Some((parent, _)) if parent > 1 && parent != child => child = parent,
            _ => return false,
        }
    }
    false
}
pub fn rpc(cfg: &Value, method: &str, params: Value) -> Result<Value> {
    let mut socket = UnixStream::connect(text(cfg, "socket")?)?;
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
fn core_id(cfg: &Value) -> Result<Value> {
    Ok(read_json(&Path::new(text(cfg, "core_state")?).join("core.json"))?["id"].clone())
}
fn recovery_foreground(store: &Store, t: &Value, harness: Harness) -> Result<Option<u32>> {
    let root = pid(&t["pid"]);
    if t["foreground"]["pid"] != t["pid"] {
        return Ok(None);
    }
    let Some(old) = store.read(text(t, "address")?)? else {
        return Ok(None);
    };
    if !matches!(old["status"].as_str(), Some("active" | "attempting"))
        || record_harness(&old).ok() != Some(harness)
        || fingerprint(root).as_deref() != old["root"].as_str()
    {
        return Ok(None);
    }
    let mut child = std::process::id();
    let mut candidate = None;
    for _ in 0..64 {
        if child == root {
            return Ok(candidate);
        }
        let Some((parent, _)) = proc_stat(child) else {
            break;
        };
        if parent <= 1 {
            break;
        }
        if harness.matches(&process_argv(child)) {
            candidate = Some(child);
        }
        child = parent;
    }
    Ok(None)
}
fn nested_hook(fg: u32, harness: Harness) -> bool {
    let mut child = std::process::id();
    for _ in 0..64 {
        if child == fg {
            return false;
        }
        if harness.owns(&process_argv(child)) {
            return true;
        }
        match proc_stat(child) {
            Some((parent, _)) if parent > 1 => child = parent,
            _ => return true,
        }
    }
    true
}
pub struct Registration<'a> {
    pub terminal: &'a str,
    pub session: &'a str,
    pub transcript: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub hook: bool,
    pub harness: Harness,
}
pub fn register(cfg: &Value, store: &Store, request: Registration<'_>) -> Result<()> {
    let Registration {
        terminal,
        session,
        transcript: supplied,
        cwd,
        hook,
        harness,
    } = request;
    if env::var("HC_TERMINAL_SOCKET")
        .ok()
        .is_some_and(|s| s != cfg["socket"])
    {
        bail!("different hc core; ignored");
    }
    if let Some(home) = env::var_os(harness.home_env()) {
        if resolve_missing(Path::new(&home))?
            != resolve_missing(Path::new(text(cfg, &harness.home_key())?))?
        {
            bail!("different agent home; ignored");
        }
    }
    let (path, meta) = harness.transcript(cfg, session, supplied, hook)?;
    let t = rpc(cfg, "terminal.get", json!({"terminal":terminal}))?;
    let fg = if harness.matches(&argv(&t["foreground"]["argv"])) {
        Some(pid(&t["foreground"]["pid"]))
    } else if hook {
        recovery_foreground(store, &t, harness)?
    } else {
        None
    };
    let fg = fg
        .filter(|_| t["state"] == "live" && t["keep"] == true)
        .ok_or_else(|| {
            anyhow!(
                "requires a live kept terminal with foreground {}",
                harness.name()
            )
        })?;
    if hook && !is_ancestor(fg, std::process::id()) {
        bail!("hook is not a child of this terminal's foreground agent");
    }
    if hook && harness.reject_nested() && nested_hook(fg, harness) {
        bail!("nested agent session; ignored");
    }
    let root = fingerprint(pid(&t["pid"])).ok_or_else(|| anyhow!("root process vanished"))?;
    let agent = fingerprint(fg).ok_or_else(|| anyhow!("agent process vanished"))?;
    let cwd = fs::canonicalize(
        cwd.filter(|s| !s.is_empty())
            .or(meta["cwd"].as_str())
            .ok_or_else(|| anyhow!("missing working directory"))?,
    )?;
    if !cwd.is_dir() {
        bail!("working directory is missing");
    }
    let boot = boot_id()?;
    let _lock = store.lock()?;
    let old = store.read(terminal)?.unwrap_or(json!({}));
    let attempt = old["status"] == "attempting"
        && old["session"] == session
        && record_harness(&old).ok() == Some(harness)
        && old["attempt_boot"] == boot;
    let mut r = json!({"version":2,"program":harness.name(),"core_id":core_id(cfg)?,"terminal":terminal,"created_ms":t["created_ms"],"session":session,"transcript":path,"cwd":cwd,"boot":boot,"root":root,"agent":agent,"status":if attempt {"attempting"} else {"active"},"updated":now()});
    if attempt {
        for key in ["attempt_boot", "attempt_root", "attempt_at"] {
            r[key] = old[key].clone();
        }
    }
    store.save(&r)?;
    log(format!("{terminal}: recorded {} {session}", harness.name()));
    Ok(())
}
pub fn hook(cfg: &Value, store: &Store, harness: Harness) -> Result<()> {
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
            cfg,
            store,
            Registration {
                terminal: &terminal,
                session,
                transcript: payload["transcript_path"].as_str(),
                cwd: payload["cwd"].as_str(),
                hook: true,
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
pub fn recovery_eligible(r: &Value, t: &Value, boot: &str, root: &str, identity: &Value) -> bool {
    r["status"] == "active"
        && !identity.is_null()
        && &r["core_id"] == identity
        && !t["created_ms"].is_null()
        && r["created_ms"] == t["created_ms"]
        && t["keep"] == true
        && t["state"] == "live"
        && (r["boot"] != boot || r["root"] != root)
}
pub fn shutting_down() -> bool {
    if stopping() {
        return true;
    }
    let Ok(mut child) = Command::new("systemctl")
        .arg("is-system-running")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return true;
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let mut out = String::new();
                return stopping()
                    || child
                        .stdout
                        .take()
                        .is_none_or(|mut s| s.read_to_string(&mut out).is_err())
                    || out.trim() == "stopping";
            }
            Ok(None) if start.elapsed() < Duration::from_secs(1) => {
                sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return true;
            }
        }
    }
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
/// Pure state transition; callers supply a consistent process/core snapshot.
pub fn reconcile_record(
    r: &mut Value,
    t: Option<&Value>,
    boot: &str,
    root: Option<&str>,
    alive: bool,
    time: f64,
) -> Option<&'static str> {
    if !matches!(r["status"].as_str(), Some("active" | "attempting")) {
        return None;
    }
    let reason = if t.is_none_or(|t| t["created_ms"] != r["created_ms"]) {
        Some("terminal removed or replaced")
    } else if t.is_some_and(|t| {
        t["keep"] != true
            || (t["state"] == "finished"
                && matches!(t["reason"].as_str(), Some("exited" | "killed")))
    }) {
        Some("terminal closed or keep disabled")
    } else {
        None
    };
    if reason.is_some() {
        return reason;
    }
    let t = t.unwrap();
    if r["boot"] != boot || r["root"].as_str() != root {
        return None;
    }
    if alive {
        r.as_object_mut().unwrap().remove("missing_since");
        if r["status"] == "attempting" && time - r["attempt_at"].as_f64().unwrap_or(time) >= 30.0 {
            r["status"] = json!("active");
        }
    } else if t["foreground"]["pid"] == t["pid"]
        && argv(&t["foreground"]["argv"])
            .first()
            .is_some_and(|s| matches!(basename(s), "bash" | "zsh" | "fish" | "sh"))
    {
        if let Some(since) = r["missing_since"].as_f64().filter(|s| *s != 0.0) {
            if time - since >= 10.0 {
                return Some("agent exited; shell remained alive");
            }
        } else {
            r["missing_since"] = json!(time);
        }
    }
    None
}
pub fn reconcile(cfg: &Value, store: &Store) -> Result<()> {
    // Serialize the snapshot with hook registration: never apply an older list
    // to a record created after that list was sampled.
    let _lock = store.lock()?;
    let reply = rpc(cfg, "terminal.list", json!({"all":true}))?;
    let terms = reply["terminals"]
        .as_array()
        .ok_or_else(|| anyhow!("invalid terminal list"))?;
    if shutting_down() {
        return Ok(());
    }
    let boot = boot_id()?;
    for mut r in store.records()? {
        if stopping() {
            break;
        }
        let before = r.clone();
        let t = terms.iter().find(|t| t["address"] == r["terminal"]);
        let root = t.and_then(|t| fingerprint(pid(&t["pid"])));
        let alive = agent_alive(&r);
        if let Some(reason) = reconcile_record(&mut r, t, &boot, root.as_deref(), alive, now()) {
            close_record(store, &mut r, reason)?;
        } else if r != before {
            store.save(&r)?;
        }
    }
    Ok(())
}
pub fn daemon(cfg: &Value, store: &Store) -> Result<()> {
    signal(libc::SIGTERM, stop as *const () as libc::sighandler_t);
    signal(libc::SIGINT, stop as *const () as libc::sighandler_t);
    log("monitor started (5 second interval)");
    let mut last = String::new();
    while !stopping() {
        match reconcile(cfg, store) {
            Ok(()) => last.clear(),
            Err(e) => {
                let msg = e.to_string();
                if msg != last {
                    log(format!("monitor waiting: {msg}"));
                    last = msg;
                }
            }
        }
        for _ in 0..10 {
            if stopping() {
                break;
            }
            sleep(Duration::from_millis(500));
        }
    }
    Ok(())
}
fn select(cfg: &Value, store: &Store, terminal: &str) -> Result<Option<Value>> {
    if terminal.is_empty()
        || env::var("HC_TERMINAL_SOCKET").ok().as_deref() != cfg["socket"].as_str()
    {
        return Ok(None);
    }
    let mut published = None;
    for _ in 0..30 {
        if stopping() {
            return Ok(None);
        }
        if let Ok(t) = rpc(cfg, "terminal.get", json!({"terminal":terminal})) {
            if pid(&t["pid"]) == std::process::id() {
                published = Some(t);
                break;
            }
        }
        sleep(Duration::from_millis(100));
    }
    let t = published.ok_or_else(|| anyhow!("core has not published this recovery shell"))?;
    let _lock = store.lock()?;
    let Some(mut r) = store.read(terminal)? else {
        return Ok(None);
    };
    let root = fingerprint(std::process::id()).ok_or_else(|| anyhow!("root process missing"))?;
    let boot = boot_id()?;
    if !recovery_eligible(&r, &t, &boot, &root, &core_id(cfg)?) {
        return Ok(None);
    }
    if r["boot"] == boot && agent_alive(&r) {
        bail!("original agent process is still alive");
    }
    record_harness(&r)?.transcript(
        cfg,
        text(&r, "session")?,
        Some(text(&r, "transcript")?),
        false,
    )?;
    r["status"] = json!("attempting");
    r["attempt_boot"] = json!(boot);
    r["attempt_root"] = json!(root);
    r["attempt_at"] = json!(now());
    r["boot"] = json!(boot);
    r["root"] = json!(root);
    store.save(&r)?;
    Ok(Some(r))
}
fn run_selected(cfg: &Value, store: &Store, terminal: &str, selected: &Value) -> Result<()> {
    env::set_current_dir(text(selected, "cwd")?)?;
    let harness = record_harness(selected)?;
    let args = harness.resume(cfg, text(selected, "session")?)?;
    log(format!(
        "{terminal}: resuming {} {}",
        harness.name(),
        string(selected, "session")
    ));
    let mut child = Command::new(&args[0])
        .args(&args[1..])
        .env_remove("CODEX_THREAD_ID")
        .env(harness.home_env(), text(cfg, &harness.home_key())?)
        .spawn()?;
    let started = Instant::now();
    let mut last_error = String::new();
    let mut child_recorded = false;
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
                if let Some(mut r) = store.read(terminal)? {
                    if r["root"] != selected["root"] || r["status"] == "closed" {
                        return Ok(());
                    }
                    let before = r.clone();
                    if !child_recorded && r["session"] == selected["session"] {
                        // A start hook can already have identified a native child
                        // beneath a node launcher. Do not overwrite that identity.
                        let registered_pid = string(&r, "agent")
                            .split(':')
                            .next()
                            .and_then(|p| p.parse().ok())
                            .unwrap_or(0);
                        if !agent_alive(&r) || !is_ancestor(child.id(), registered_pid) {
                            r["agent"] = json!(fingerprint(child.id()).unwrap_or("0:0".into()));
                        }
                    }
                    if started.elapsed() >= Duration::from_secs(30) && r["status"] == "attempting" {
                        r["status"] = json!("active");
                    }
                    if r != before {
                        store.save(&r)?;
                    }
                    child_recorded = true;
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
    if !shutting_down() {
        let _lock = store.lock()?;
        if let Some(mut r) = store.read(terminal)? {
            close_record(store, &mut r, &format!("resumed agent ended ({status})"))?;
        }
    }
    Ok(())
}
pub fn shell(cfg: Result<Value>, store: &Store) -> Result<()> {
    let cfg = match cfg {
        Ok(cfg) => cfg,
        Err(e) => {
            log(format!("config unavailable; opening default shell: {e}"));
            json!({"shell":[env::var("SHELL").unwrap_or("/bin/sh".into())]})
        }
    };
    signal(libc::SIGTERM, stop as *const () as libc::sighandler_t);
    signal(libc::SIGHUP, stop as *const () as libc::sighandler_t);
    signal(libc::SIGINT, noop as *const () as libc::sighandler_t);
    signal(libc::SIGQUIT, noop as *const () as libc::sighandler_t);
    let terminal = env::var("HC_TERMINAL_ID").unwrap_or_default();
    let result = select(&cfg, store, &terminal).and_then(|r| match r {
        Some(r) if !stopping() => run_selected(&cfg, store, &terminal, &r),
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
    let args = argv(&cfg["shell"]);
    if args.is_empty() {
        bail!("configured shell is empty");
    }
    Err(Command::new(&args[0]).args(&args[1..]).exec().into())
}
