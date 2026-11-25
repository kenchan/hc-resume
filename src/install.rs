use crate::{harness::Harness, read_json, store::atomic_write, text};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

const BEGIN: &str = "# BEGIN hc-resume managed shell\n";
const END: &str = "# END hc-resume managed shell\n";
pub type Plan = BTreeMap<PathBuf, (Vec<u8>, u32)>;
pub struct Options {
    pub home: PathBuf,
    pub config_root: PathBuf,
    pub state_root: PathBuf,
    pub runtime: PathBuf,
    pub source: PathBuf,
    pub agents: Vec<Harness>,
    pub binaries: BTreeMap<String, String>,
}
fn json_or(path: &Path) -> Result<Value> {
    if path.exists() {
        read_json(path)
    } else {
        Ok(json!({}))
    }
}
fn add_json(plan: &mut Plan, path: PathBuf, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    plan.insert(path, (bytes, 0o600));
    Ok(())
}
pub fn shell_quote(s: &str) -> String {
    // Match Python shlex.quote so managed hooks keep the same command on migration.
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b))
    {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
pub fn systemd_quote(s: &str) -> Result<String> {
    if s.contains(['\n', '\r']) {
        bail!("newlines are not allowed in installation paths");
    }
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
    ))
}
pub fn which(s: &str) -> Option<String> {
    env::split_paths(&env::var_os("PATH")?)
        .map(|p| p.join(s))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}
fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
pub fn plan_install(o: &Options) -> Result<Plan> {
    let config_path = o.config_root.join("hc-resume/config.json");
    let state = o.state_root.join("hc-resume");
    let old = json_or(&state.join("install.json"))?;
    let mut cfg = json_or(&config_path)?;
    let cfg_map = cfg
        .as_object_mut()
        .ok_or_else(|| anyhow!("config must be an object"))?;
    cfg_map
        .entry("socket")
        .or_insert(json!(o.runtime.join("herdr-core/default.sock")));
    cfg_map
        .entry("core_state")
        .or_insert(json!(o.state_root.join("herdr-core/default")));
    cfg_map
        .entry("shell")
        .or_insert(json!([env::var("SHELL").unwrap_or("/bin/sh".into())]));
    let launcher = o.home.join(".local/bin/hc-resume");
    let binary = o.home.join(".local/lib/hc-resume/hc-resume");
    let mut plan = Plan::new();
    plan.insert(binary.clone(), (fs::read(&o.source)?, 0o755));
    let launch = format!(
        "#!/bin/sh\nexport HC_RESUME_CONFIG={}\nexport HC_RESUME_STATE={}\nexec {} \"$@\"\n",
        shell_quote(&path_string(&config_path)),
        shell_quote(&path_string(&state)),
        shell_quote(&path_string(&binary))
    );
    plan.insert(launcher.clone(), (launch.into_bytes(), 0o755));
    let mut entries = Vec::new();
    for h in &o.agents {
        let name = h.name();
        let map = cfg.as_object_mut().unwrap();
        if let Some(bin) = o.binaries.get(name) {
            map.insert(name.into(), json!(bin));
        } else {
            map.entry(name).or_insert(json!(
                which(name).unwrap_or(path_string(&o.home.join(".local/bin").join(name)))
            ));
        }
        map.entry(h.home_key()).or_insert(json!(
            env::var(h.home_env()).unwrap_or(path_string(&o.home.join(format!(".{name}"))))
        ));
        let path = Path::new(text(&cfg, &h.home_key())?).join(h.hook_file());
        let mut doc = json_or(&path)?;
        let obj = doc
            .as_object_mut()
            .ok_or_else(|| anyhow!("hook settings must be an object"))?;
        let hooks = obj
            .entry("hooks")
            .or_insert(json!({}))
            .as_object_mut()
            .ok_or_else(|| anyhow!("hooks must be an object"))?;
        let groups = hooks
            .entry("SessionStart")
            .or_insert(json!([]))
            .as_array_mut()
            .ok_or_else(|| anyhow!("SessionStart must be an array"))?;
        let generated = format!(
            "{} hook --agent {name}",
            shell_quote(&path_string(&launcher))
        );
        // Keep a manifest-backed, already trusted compatibility hook on upgrade.
        let managed: Vec<&str> = old["hooks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["path"].as_str() == path.to_str())
            .filter_map(|e| e["command"].as_str())
            .collect();
        let present = |command: &str| {
            groups.iter().any(|g| {
                g["hooks"]
                    .as_array()
                    .is_some_and(|hs| hs.iter().any(|h| h["command"] == command))
            })
        };
        let command = managed
            .iter()
            .copied()
            .find(|c| *c != generated && present(c))
            .or_else(|| managed.iter().copied().find(|c| present(c)))
            .unwrap_or(&generated)
            .to_owned();
        // Remove only known managed duplicates; retain unrelated handlers/groups.
        let mut seen = false;
        for group in groups.iter_mut() {
            if let Some(handlers) = group["hooks"].as_array_mut() {
                handlers.retain(|h| {
                    let Some(c) = h["command"].as_str() else {
                        return true;
                    };
                    if c == command {
                        if seen {
                            false
                        } else {
                            seen = true;
                            true
                        }
                    } else {
                        c != generated && !managed.contains(&c)
                    }
                });
            }
        }
        groups.retain(|g| g["hooks"].as_array().is_none_or(|hs| !hs.is_empty()));
        if !seen {
            groups.push(json!({"hooks":[{"type":"command","command":command,"timeout":5}]}));
        }
        add_json(&mut plan, path.clone(), &doc)?;
        entries.push(json!({"path":path,"command":command}));
    }
    add_json(&mut plan, config_path, &cfg)?;
    let core = o.config_root.join("herdr-core/config.toml");
    let original = if core.exists() {
        fs::read_to_string(&core)?
    } else {
        String::new()
    };
    let parsed: toml::Value = toml::from_str(&original)?;
    if !original.contains(BEGIN) && parsed.get("shell").is_some() {
        bail!("herdr-core already has a custom shell; review it before installing");
    }
    let block = format!(
        "{BEGIN}shell = {}\n{END}",
        serde_json::to_string(&json!([launcher, "shell"]))?
    );
    let core_text = if let Some((head, rest)) = original.split_once(BEGIN) {
        let (_, tail) = rest
            .split_once(END)
            .ok_or_else(|| anyhow!("incomplete managed shell block"))?;
        format!("{head}{block}{tail}")
    } else {
        format!("{block}{original}")
    };
    let _: toml::Value = toml::from_str(&core_text)?;
    plan.insert(core.clone(), (core_text.into_bytes(), 0o600));
    let hc = o
        .binaries
        .get("hc")
        .cloned()
        .or_else(|| which("hc"))
        .ok_or_else(|| anyhow!("hc not found; supply --hc /absolute/path"))?;
    let mut paths = vec![
        o.home.join(".local/bin"),
        Path::new(&hc).parent().unwrap_or(Path::new(".")).to_owned(),
    ];
    for h in &o.agents {
        paths.push(
            Path::new(text(&cfg, h.name())?)
                .parent()
                .unwrap_or(Path::new("."))
                .to_owned(),
        );
    }
    paths.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    let path = path_string(Path::new(&env::join_paths(paths)?));
    let environment = [
        ("PATH", path),
        ("XDG_CONFIG_HOME", path_string(&o.config_root)),
        ("XDG_STATE_HOME", path_string(&o.state_root)),
        ("HC_SOCKET", text(&cfg, "socket")?.into()),
    ]
    .iter()
    .map(|(k, v)| {
        Ok(format!(
            "Environment={}",
            systemd_quote(&format!("{k}={v}"))?
        ))
    })
    .collect::<Result<Vec<_>>>()?
    .join("\n");
    let units = o.config_root.join("systemd/user");
    let core_unit = units.join("hc-resume-core.service");
    let monitor_unit = units.join("hc-resume.service");
    plan.insert(core_unit.clone(),(format!("[Unit]\nDescription=Start herdr-core for kept terminal recovery\nAfter=network.target\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\n{environment}\nExecStart={} server start\nKillMode=process\nTimeoutStartSec=30\n\n[Install]\nWantedBy=default.target\n",systemd_quote(&hc)?).into_bytes(),0o644));
    plan.insert(monitor_unit.clone(),(format!("[Unit]\nDescription=Monitor agent recovery records for herdr-core\nWants=hc-resume-core.service\nAfter=hc-resume-core.service\n\n[Service]\nType=simple\n{environment}\nExecStart={} daemon\nRestart=on-failure\nRestartSec=5\nTimeoutStopSec=5\nUMask=0077\nNoNewPrivileges=true\n\n[Install]\nWantedBy=default.target\n",systemd_quote(&path_string(&launcher))?).into_bytes(),0o644));
    let manifest = state.join("install.json");
    let mut hooks = BTreeMap::new();
    for e in old["hooks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| !entries.iter().any(|new| new["path"] == e["path"]))
        .chain(entries.iter())
    {
        hooks.insert(
            (text(e, "path")?.to_owned(), text(e, "command")?.to_owned()),
            e.clone(),
        );
    }
    add_json(
        &mut plan,
        manifest,
        &json!({"version":2,"core_config":core,"shell_block":block,"hooks":hooks.values().collect::<Vec<_>>(),"launcher":launcher,"binary":binary,"units":[monitor_unit,core_unit]}),
    )?;
    Ok(plan)
}
pub fn apply_plan(plan: &Plan, state: &Path, dry_run: bool) -> Result<()> {
    let changed: Vec<_> = plan
        .iter()
        .filter(|(p, (bytes, mode))| {
            fs::read(p).ok().as_ref() != Some(bytes)
                || fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o777 != *mode)
        })
        .collect();
    for (p, _) in &changed {
        println!(
            "{} {}",
            if dry_run { "would write" } else { "write" },
            p.display()
        );
    }
    if dry_run || changed.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(state)?;
    fs::set_permissions(state, fs::Permissions::from_mode(0o700))?;
    let backup =
        state
            .join("install-backups")
            .join(format!("{}-{}", crate::now(), std::process::id()));
    fs::create_dir_all(&backup)?;
    fs::set_permissions(&backup, fs::Permissions::from_mode(0o700))?;
    // Stage every write and back up every original before publishing any change.
    // Dependencies and manifest precede hooks/services/core config, so even a
    // power loss leaves references pointing at existing executables and cleanup
    // information available. Ordinary commit failures roll back completed writes.
    let manifest_path = state.join("install.json");
    let manifest: Option<Value> = plan
        .get(&manifest_path)
        .map(|(bytes, _)| serde_json::from_slice(bytes))
        .transpose()?;
    let mut ordered = changed;
    if let Some(m) = &manifest {
        ordered.sort_by_key(|(p, _)| {
            if p.to_str() == m["binary"].as_str() {
                0
            } else if p.to_str() == m["launcher"].as_str() {
                1
            } else if *p == &manifest_path {
                2
            } else if p.to_str() == m["core_config"].as_str() {
                4
            } else {
                3
            }
        });
    }
    let mut staged = Vec::new();
    let mut originals = Vec::new();
    let mut journal = Vec::new();
    for (i, (path, (bytes, mode))) in ordered.iter().enumerate() {
        let original = if path.exists() {
            let content = fs::read(path)?;
            let original_mode = fs::metadata(path)?.permissions().mode() & 0o777;
            let saved = backup.join(format!(
                "{i}-{}",
                path.file_name().unwrap().to_string_lossy()
            ));
            atomic_write(&saved, &content, 0o600)?;
            journal.push(json!({"path":path,"backup":saved,"mode":original_mode}));
            Some((content, original_mode))
        } else {
            journal.push(json!({"path":path,"backup":null}));
            None
        };
        let parent = path.parent().ok_or_else(|| anyhow!("missing parent"))?;
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(*mode))?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        staged.push(((*path).clone(), temp));
        originals.push(((*path).clone(), original));
    }
    atomic_write(
        &backup.join("restore.json"),
        &serde_json::to_vec_pretty(&journal)?,
        0o600,
    )?;
    for (index, (path, temp)) in staged.into_iter().enumerate() {
        let commit = (|| -> Result<()> {
            temp.persist(&path)?;
            fs::File::open(path.parent().unwrap())?.sync_all()?;
            Ok(())
        })();
        if let Err(error) = commit {
            let mut failures = Vec::new();
            for (path, original) in originals[..=index].iter().rev() {
                let restored = match original {
                    Some((bytes, mode)) => atomic_write(path, bytes, *mode),
                    None => match fs::remove_file(path) {
                        Ok(()) => Ok(()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(e) => Err(e.into()),
                    },
                };
                if let Err(e) = restored {
                    failures.push(format!("{}: {e}", path.display()));
                }
            }
            bail!(
                "installation write failed: {error}; rollback failures: {failures:?}; backups: {}",
                backup.display()
            );
        }
    }
    println!("backups: {}", backup.display());
    Ok(())
}
pub fn plan_uninstall(manifest: &Path) -> Result<(Plan, Vec<PathBuf>)> {
    let m = read_json(manifest)?;
    let mut plan = Plan::new();
    let core = PathBuf::from(text(&m, "core_config")?);
    if core.exists() {
        let content = fs::read_to_string(&core)?;
        let block = text(&m, "shell_block")?;
        if content.contains(block) {
            plan.insert(core, (content.replacen(block, "", 1).into_bytes(), 0o600));
        } else {
            let parsed: toml::Value = toml::from_str(&content)?;
            if content.contains(BEGIN) || parsed.get("shell").is_some() {
                bail!("managed core shell changed; remove it manually before uninstalling");
            }
            // The reference was already removed by an earlier uninstall attempt.
        }
    }
    for e in m["hooks"]
        .as_array()
        .ok_or_else(|| anyhow!("invalid manifest hooks"))?
    {
        let path = PathBuf::from(text(e, "path")?);
        if !path.exists() {
            continue;
        }
        let mut doc = if let Some((bytes, _)) = plan.get(&path) {
            serde_json::from_slice(bytes)?
        } else {
            read_json(&path)?
        };
        if let Some(groups) = doc["hooks"]["SessionStart"].as_array_mut() {
            for g in groups.iter_mut() {
                if let Some(hs) = g["hooks"].as_array_mut() {
                    hs.retain(|h| h["command"] != e["command"]);
                }
            }
            groups.retain(|g| g["hooks"].as_array().is_some_and(|hs| !hs.is_empty()));
        }
        add_json(&mut plan, path, &doc)?;
    }
    let mut remove = Vec::new();
    for p in m["units"]
        .as_array()
        .ok_or_else(|| anyhow!("invalid manifest units"))?
    {
        remove.push(
            p.as_str()
                .ok_or_else(|| anyhow!("invalid unit path"))?
                .into(),
        );
    }
    remove.push(PathBuf::from(text(&m, "launcher")?));
    if let Some(p) = m["binary"].as_str() {
        remove.push(p.into());
    }
    // Caller must retain this until unit cleanup and daemon-reload succeed.
    remove.push(manifest.to_owned());
    Ok((plan, remove))
}
pub fn systemctl(args: &[&str]) -> Result<()> {
    if !Command::new("systemctl")
        .arg("--user")
        .args(args)
        .status()?
        .success()
    {
        bail!("systemctl failed");
    }
    Ok(())
}
