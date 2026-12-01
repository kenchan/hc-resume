//! The `init` snippet in real interactive shells driven through a
//! pseudo-terminal: only a deliberate exit (status 0) settles a record.
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::{fs::PermissionsExt, process::CommandExt},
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

/// Writes the record an agent would leave, owned by the calling shell, then
/// optionally stops itself like Ctrl+Z before exiting with `$3`.
const AGENT: &str = r#"#!/bin/sh
printf '{"core_id":"c1","terminal":"t1","status":"active","session":"%s","root":"%s"}' \
  "$2" "$HC_RESUME_ROOT" > "$1"
[ "$4" = stop ] && kill -TSTP $$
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
                std::ptr::null_mut(),
                std::ptr::null_mut(),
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
        .env("HC_RESUME_CORE", "c1")
        .env("HOME", base);
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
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

/// Types the root token the recovery wrapper would export, `before`, the
/// `init` snippet, then `lines` into `shell`, and waits until every line has run.
fn run_shell(shell: (&str, &[&str]), base: &Path, before: &[&str], lines: &[&str]) {
    let (name, argv) = shell;
    let root = if name == "fish" {
        "set -gx HC_RESUME_ROOT $fish_pid-1"
    } else {
        "export HC_RESUME_ROOT=$$-1"
    };
    let init = if name == "fish" {
        format!("{BIN} init fish | source")
    } else {
        format!("eval \"$({BIN} init {name})\"")
    };
    let done = base.join("done");
    let _ = fs::remove_file(&done);
    let mut pty = Pty::spawn(argv, base);
    let script = [root]
        .into_iter()
        .chain(before.iter().copied())
        .chain([init.as_str()])
        .chain(lines.iter().copied())
        .chain(["touch done"]);
    for line in script {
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
    fs::create_dir_all(base.join("records/c1")).unwrap();
    fs::write(base.join("agent.sh"), AGENT).unwrap();
    let record = base.join("records/c1/t1.json");
    (dir, base, record)
}

fn read(record: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(record).unwrap()).unwrap()
}

fn assert_kept_after_signal(record: &Path, shell: &str) {
    let saved = read(record);
    assert_eq!(
        (&saved["status"], &saved["agent_exit"]),
        (&"active".into(), &143.into()),
        "{shell}"
    );
}

#[test]
fn only_status_zero_closes_and_later_success_keeps_signal_exit() {
    for shell in installed_shells() {
        let (_dir, base, record) = fixture();
        let agent = format!("sh agent.sh {} {SID}", record.display());

        run_shell(shell, &base, &[], &[&format!("{agent} 143"), "true"]);
        assert_kept_after_signal(&record, shell.0);

        run_shell(shell, &base, &[], &[&format!("{agent} 0")]);
        assert_eq!(read(&record)["status"], "closed", "{}", shell.0);
    }
}

#[test]
fn a_stopped_agent_is_not_settled_until_it_exits() {
    for shell in installed_shells() {
        let (_dir, base, record) = fixture();
        let agent = format!("sh agent.sh {} {SID} 0 stop", record.display());
        run_shell(shell, &base, &[], &[&agent, "true", "fg"]);
        assert_eq!(read(&record)["status"], "closed", "{}", shell.0);
        run_shell(shell, &base, &[], &[&agent, "true"]);
        assert_eq!(read(&record)["status"], "active", "{}: stopped", shell.0);
        // Only a job's state counts, not the word in a running job's command.
        let deliberate = format!("sh agent.sh {} {SID} 0", record.display());
        run_shell(
            shell,
            &base,
            &[],
            &["sh -c 'sleep 10' stopped &", &deliberate],
        );
        assert_eq!(read(&record)["status"], "closed", "{}: running", shell.0);
    }
}

#[test]
fn other_prompt_hooks_cannot_turn_a_signal_into_success() {
    for shell in installed_shells() {
        let (before, after): (&[&str], &[&str]) = match shell.0 {
            "bash" => (
                &["PROMPT_COMMAND=\"true\""],
                &["PROMPT_COMMAND=\"true;$PROMPT_COMMAND\""],
            ),
            "zsh" => (
                &["precmd() { true }"],
                &[
                    "other_precmd() { true }",
                    "precmd_functions=(other_precmd $precmd_functions)",
                ],
            ),
            _ => (
                &["function other_before --on-event fish_postexec; true; end"],
                &["function other_after --on-event fish_postexec; true; end"],
            ),
        };
        let (_dir, base, record) = fixture();
        let agent = format!("sh agent.sh {} {SID} 143", record.display());
        run_shell(shell, &base, before, &[after, &[agent.as_str()]].concat());
        assert_kept_after_signal(&record, shell.0);
    }
}

#[test]
fn codex_gets_no_daemon_unless_user_defined_codex() {
    for shell in installed_shells() {
        let (_dir, base, _) = fixture();
        fs::create_dir(base.join("bin")).unwrap();
        let fake = base.join("bin/codex");
        fs::write(&fake, "#!/bin/sh\necho \"$*\" >> calls\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let calls = base.join("calls");

        run_shell(
            shell,
            &base,
            &[],
            &[
                "codex resume x",
                "codex --remote ws://h",
                "codex --no-daemon",
            ],
        );
        assert_eq!(
            fs::read_to_string(&calls)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            ["--no-daemon resume x", "--remote ws://h", "--no-daemon"],
            "{}",
            shell.0
        );

        fs::remove_file(&calls).unwrap();
        let user_codex = if shell.0 == "fish" {
            "function codex; echo user >> calls; end"
        } else {
            "alias codex='echo user >> calls'"
        };
        run_shell(shell, &base, &[user_codex], &["codex resume x"]);
        assert!(
            fs::read_to_string(&calls).unwrap().starts_with("user"),
            "{}",
            shell.0
        );
    }
}
