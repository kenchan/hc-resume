use crate::text;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::{
    fs,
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
    pub fn home_key(self) -> String {
        format!("{}_home", self.name())
    }
    pub fn home_env(self) -> &'static str {
        match self {
            Self::Codex => "CODEX_HOME",
            Self::Claude => "CLAUDE_CONFIG_DIR",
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
    pub fn resume(self, cfg: &Value, session: &str) -> Result<Vec<String>> {
        let id = uuid::Uuid::parse_str(session)?.to_string();
        let bin = text(cfg, self.name())?;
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
        cfg: &Value,
        session: &str,
        supplied: Option<&str>,
        pending: bool,
    ) -> Result<(PathBuf, Value)> {
        let session = uuid::Uuid::parse_str(session)?.to_string();
        let base = resolve_missing(&Path::new(text(cfg, &self.home_key())?).join(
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
