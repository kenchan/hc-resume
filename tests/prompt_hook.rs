//! The `init` snippet in real interactive shells driven through a
//! pseudo-terminal: only a deliberate exit (status 0) settles a record.
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_hc-resume");
const SID: &str = "11111111-1111-4111-8111-111111111111";
const SHELLS: &[(&str, &[&str])] = &[
    ("bash", &["bash", "--norc", "--noprofile", "-i"]),
    ("zsh", &["zsh", "-f", "-i"]),
    ("fish", &["fish", "--no-config", "-i"]),
];

/// Writes the record an agent would leave: owned by the calling shell, with an
/// agent fingerprint that is no longer alive once this script exits.
const AGENT: &str = r#"#!/bin/sh
fp() { pid=$1; set -- $(sed 's/.*) //' "/proc/$pid/stat"); shift 19; echo "$pid:$1"; }
printf '{"terminal":"t1","status":"active","session":"%s","boot":"%s","root":"%s","agent":"%s"}' \
  "$2" "$(cat /proc/sys/kernel/random/boot_id)" "$(fp "$PPID")" "$(fp $$)" > "$1"
exit "$3"
"#;

fn installed_shells() -> Vec<(&'static str, &'static [&'static str])> {
    let found: Vec<_> = SHELLS
        .iter()
        .copied()
        .filter(|(name, _)| {
            Command::new("sh")
                .args(["-c", &format!("command -v {name}")])
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
        .collect();
    eprintln!(
        "prompt-hook shells: {:?}",
        found.iter().map(|s| s.0).collect::<Vec<_>>()
    );
    found
}

fn wait_for(what: &str, cond: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(8);
    while !cond() {
        assert!(Instant::now() < until, "timed out: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// An interactive shell whose controlling terminal is a fresh pseudo-terminal.
/// Dropping it kills the shell, so a failed assertion leaves nothing behind.
struct Pty {
    child: Child,
    input: File,
}

impl Pty {
    fn spawn(argv: &[&str], base: &Path) -> Self {
        let (mut master, mut slave) = (-1, -1);
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert_eq!(rc, 0, "openpty: {}", std::io::Error::last_os_error());
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        let mut cmd = Command::new(argv[0]);
        cmd.args(&argv[1..])
            .current_dir(base)
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave));
        for (key, _) in std::env::vars() {
            if ["HC_", "CODEX_", "CLAUDE_"]
                .iter()
                .any(|p| key.starts_with(p))
            {
                cmd.env_remove(key);
            }
        }
        let path = format!(
            "{}:{}",
            base.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        cmd.envs([
            ("HC_TERMINAL_ID", "t1"),
            ("HC_RESUME_LAUNCHER", BIN),
            ("TERM", "dumb"),
            ("PATH", &path),
        ])
        .env("HC_RESUME_STATE", base.join("records"))
        .env("HOME", base);
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = cmd.spawn().unwrap();
        let mut output = File::from(master);
        let input = output.try_clone().unwrap();
        // The shell blocks once the terminal buffer fills, so keep draining it.
        thread::spawn(move || {
            let mut buf = [0; 65536];
            while output.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        Pty { child, input }
    }

    fn type_line(&mut self, line: &str) {
        self.input
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
        thread::sleep(Duration::from_millis(300));
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Types `lines` into `shell` after loading the `init` snippet, then waits
/// until every line has run.
fn run_shell(shell: (&str, &[&str]), base: &Path, lines: &[String]) {
    let (name, argv) = shell;
    let init = if name == "fish" {
        format!("{BIN} init fish | source")
    } else {
        format!("eval \"$({BIN} init {name})\"")
    };
    let done = base.join("done");
    let _ = fs::remove_file(&done);
    let mut pty = Pty::spawn(argv, base);
    for line in [init]
        .iter()
        .chain(lines)
        .chain([&"touch done".to_string()])
    {
        pty.type_line(line);
    }
    wait_for(&format!("{name} ran every line"), || done.exists());
    thread::sleep(Duration::from_millis(300));
}

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("hc-prompt-")
        .tempdir()
        .unwrap();
    let base = dir.path().to_path_buf();
    fs::create_dir(base.join("records")).unwrap();
    fs::write(base.join("agent.sh"), AGENT).unwrap();
    let record = base.join("records/t1.json");
    (dir, base, record)
}

fn read(record: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(record).unwrap()).unwrap()
}

#[test]
fn only_status_zero_closes_and_later_success_keeps_signal_exit() {
    for shell in installed_shells() {
        let (_dir, base, record) = fixture();
        let agent = format!("sh agent.sh {} {SID}", record.display());

        run_shell(shell, &base, &[format!("{agent} 143"), "true".into()]);
        let saved = read(&record);
        assert_eq!(
            (&saved["status"], &saved["agent_exit"]),
            (&"active".into(), &143.into()),
            "{}",
            shell.0
        );

        run_shell(shell, &base, &[format!("{agent} 0")]);
        assert_eq!(read(&record)["status"], "closed", "{}", shell.0);
    }
}
