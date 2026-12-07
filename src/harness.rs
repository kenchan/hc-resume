use crate::text;
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harness {
    Codex,
    Claude,
}
impl Harness {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "codex" => Ok(Self::Codex),
            "claude" => Ok(Self::Claude),
            _ => bail!("unsupported harness: {name}"),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        }
    }
    /// Variables that select the agent's configuration directory, and with it
    /// its credentials: Claude keeps a separate keychain entry whenever
    /// `CLAUDE_CONFIG_DIR` is set, even to the default directory. They are
    /// recorded as the agent saw them and restored only when recorded.
    pub fn recorded_env(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["CODEX_HOME"],
            Self::Claude => &["CLAUDE_CONFIG_DIR"],
        }
    }
    /// The recorded variables set in this process; empty ones count as unset.
    pub fn capture_env(self) -> Map<String, Value> {
        self.recorded_env()
            .iter()
            .filter_map(|k| {
                env::var(k)
                    .ok()
                    .filter(|v| !v.is_empty())
                    .map(|v| ((*k).to_owned(), json!(v)))
            })
            .collect()
    }
    /// The configuration directory the agent uses with the variables in `env`.
    pub fn home_in(self, env: &Value, home: &Path) -> PathBuf {
        match env[self.recorded_env()[0]]
            .as_str()
            .filter(|v| !v.is_empty())
        {
            Some(dir) => dir.into(),
            None => home.join(format!(".{}", self.name())),
        }
    }
    pub fn hook_file(self) -> &'static str {
        match self {
            Self::Codex => "hooks.json",
            Self::Claude => "settings.json",
        }
    }
    /// Claude reports `startup` for a new process and `resume`, `clear` or
    /// `compact` for a switch within one. Codex's nested sessions are told
    /// apart by `accepts_hook` and transcript metadata instead.
    pub fn fresh_start(self, payload: &Value) -> bool {
        self == Self::Claude && payload["source"] == "startup"
    }
    pub fn accepts_hook(self, payload: &Value, inherited: Option<&str>) -> bool {
        payload["hook_event_name"] == "SessionStart"
            && (self != Self::Codex
                || inherited.is_none_or(|id| id.is_empty() || payload["session_id"] == id))
    }
    fn owns(self, argv: &[String]) -> bool {
        let name = argv.first().map(|s| basename(s)).unwrap_or("");
        name == self.name()
            || (self == Self::Claude
                && matches!(name, "node" | "nodejs")
                && argv.get(1).is_some_and(|s| {
                    s.contains("/@anthropic-ai/claude-code/") && basename(s) == "cli.js"
                }))
    }
    pub fn matches(self, argv: &[String]) -> bool {
        if !self.owns(argv) {
            return false;
        }
        if self == Self::Codex {
            return argv.get(1).is_none_or(|s| s != "exec");
        }
        let offset = if matches!(basename(&argv[0]), "node" | "nodejs") {
            2
        } else {
            1
        };
        !argv[offset..].iter().any(|a| {
            a == "--no-session-persistence"
                || a == "--print"
                || a.starts_with("--print=")
                || (a.starts_with("-p") && !a.starts_with("--"))
        })
    }
    /// The executable to record for `foreground`: its own path, or the name
    /// it was started by looked up in this (the agent's) PATH. The core that
    /// runs recovery has only a minimal PATH.
    pub fn executable(self, foreground: &[String]) -> Option<String> {
        match foreground.first().filter(|a| basename(a) == self.name()) {
            Some(path) if Path::new(path).is_absolute() => Some(path.clone()),
            Some(name) if !name.contains('/') => which(name),
            _ => which(self.name()),
        }
    }
    pub fn resume(self, bin: &str, session: &str) -> Result<Vec<String>> {
        let id = uuid::Uuid::parse_str(session)?.to_string();
        // Recovery starts in the recorded working directory, where a relative
        // path would run a file from that workspace.
        if !Path::new(bin).is_absolute() {
            bail!("{} path must be absolute: {bin}", self.name());
        }
        let mut argv = vec![bin.to_owned()];
        argv.extend(match self {
            Self::Codex => vec!["--no-daemon".into(), "resume".into(), id],
            Self::Claude => vec!["--resume".into(), id],
        });
        Ok(argv)
    }
    pub fn transcript(
        self,
        env: &Value,
        session: &str,
        supplied: Option<&str>,
        pending: bool,
    ) -> Result<(PathBuf, Value)> {
        let session = uuid::Uuid::parse_str(session)?.to_string();
        let base = resolve_missing(&self.home_in(env, &crate::home()?).join(
            if self == Self::Codex {
                "sessions"
            } else {
                "projects"
            },
        ))?;
        let paths: Vec<PathBuf> = if let Some(path) = supplied {
            vec![path.into()]
        } else {
            walkdir::WalkDir::new(&base)
                .follow_links(false)
                .into_iter()
                .filter_map(|e| e.ok())
                .filter(|e| {
                    e.file_type().is_file()
                        && e.file_name()
                            .to_string_lossy()
                            .ends_with(&format!("{session}.jsonl"))
                })
                .map(|e| e.into_path())
                .collect()
        };
        for candidate in paths {
            let Ok(path) = resolve_missing(&candidate) else {
                continue;
            };
            if !path.starts_with(&base) {
                continue;
            }
            if self == Self::Claude {
                if path.parent().and_then(Path::parent) != Some(base.as_path())
                    || path.file_name().and_then(|p| p.to_str())
                        != Some(&format!("{session}.jsonl"))
                {
                    continue;
                }
                if pending && !path.exists() {
                    return Ok((path, json!({})));
                }
            }
            let Ok(file) = fs::File::open(&path) else {
                continue;
            };
            let mut reader = BufReader::new(file);
            let count = if self == Self::Codex { 1 } else { 100 };
            for _ in 0..count {
                let mut line = String::new();
                if reader
                    .by_ref()
                    .take(1024 * 1024)
                    .read_line(&mut line)
                    .unwrap_or(0)
                    == 0
                {
                    break;
                }
                let Ok(row) = serde_json::from_str::<Value>(&line) else {
                    break;
                };
                if self == Self::Codex
                    && row["type"] == "session_meta"
                    && row["payload"]["id"] == session
                    && matches!(row["payload"]["source"].as_str(), Some("cli" | "vscode"))
                {
                    return Ok((path, row["payload"].clone()));
                }
                if self == Self::Claude && row["sessionId"] == session && row["isSidechain"] != true
                {
                    return Ok((path, json!({"cwd":row["cwd"]})));
                }
            }
            if self == Self::Claude && pending && fs::metadata(&path)?.len() == 0 {
                return Ok((path, json!({})));
            }
        }
        bail!("no matching interactive {} transcript", self.name())
    }
}
/// `name` in PATH; relative entries are skipped, as they depend on the cwd.
pub fn which(name: &str) -> Option<String> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}
pub fn basename(s: &str) -> &str {
    Path::new(s)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("")
}
pub fn argv(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}
pub fn record_harness(v: &Value) -> Result<Harness> {
    Harness::parse(text(v, "program")?)
}
pub fn resolve_missing(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return Ok(fs::canonicalize(path)?);
    }
    if path.symlink_metadata().is_ok() {
        bail!("dangling symlink: {}", path.display());
    }
    let name = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("invalid path"))?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(resolve_missing(parent)?.join(name))
}
