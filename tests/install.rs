use hc_resume::{
    harness::Harness,
    install::{self, Options},
    read_json,
};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};
fn options(home: &Path) -> Options {
    Options {
        home: home.into(),
        config_root: home.join("config"),
        state_root: home.join("state"),
        source: std::env::current_exe().unwrap(),
        agents: vec![Harness::Codex, Harness::Claude],
        agent_env: json!({"CODEX_HOME":home.join("codex"),"CLAUDE_CONFIG_DIR":home.join("claude")}),
        binaries: [
            ("hc", "/usr/bin/true"),
            ("codex", "/opt/codex"),
            ("claude", "/opt/claude"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into(),
    }
}
/// Agent homes from an earlier version's config, which no longer locate hooks.
fn configure(o: &Options) {
    fs::create_dir_all(o.config_root.join("hc-resume")).unwrap();
    fs::write(
        o.config_root.join("hc-resume/config.json"),
        json!({"codex_home":o.home.join("stale"),"claude_home":o.home.join("stale")}).to_string(),
    )
    .unwrap();
}
#[test]
fn install_is_private_idempotent_and_preserves_settings() {
    let temp = tempfile::Builder::new()
        .prefix("hc installer ")
        .tempdir()
        .unwrap();
    let mut o = options(temp.path());
    configure(&o);
    fs::create_dir(o.home.join("claude")).unwrap();
    let hooks = o.home.join("claude/settings.json");
    fs::write(
        &hooks,
        r#"{"model":"custom","hooks":{"SessionStart":[{"hooks":[{"command":"existing-hook","type":"command"}]}]},"env":{"Z":"1","A":"2"}}"#,
    )
    .unwrap();
    let key_order = |doc: &Value| -> Vec<String> {
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        [keys(doc), keys(&doc["env"])].concat()
    };
    let user_order = ["model", "hooks", "env", "Z", "A"];
    let state = o.state_root.join("hc-resume");
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    assert_eq!(install::plan_install(&o).unwrap(), plan);
    let doc = read_json(&hooks).unwrap();
    assert_eq!(doc["model"], "custom");
    assert_eq!(key_order(&doc), user_order);
    assert_eq!(doc["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
    assert_eq!(
        fs::metadata(&hooks).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&state).unwrap().permissions().mode() & 0o777,
        0o700
    );
    o.agents = vec![Harness::Claude];
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    assert_eq!(
        read_json(&state.join("install.json")).unwrap()["hooks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    o.binaries.insert("claude".into(), "/new/claude".into());
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    assert_eq!(
        read_json(&o.config_root.join("hc-resume/config.json")).unwrap()["claude"],
        "/new/claude"
    );
    o.binaries.insert("claude".into(), "bin/claude".into());
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    assert_eq!(
        read_json(&o.config_root.join("hc-resume/config.json")).unwrap()["claude"],
        std::env::current_dir()
            .unwrap()
            .join("bin/claude")
            .to_str()
            .unwrap()
    );
    let (plan, removed) = install::plan_uninstall(&state.join("install.json")).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    let doc = read_json(&hooks).unwrap();
    assert_eq!(doc["model"], "custom");
    assert_eq!(key_order(&doc), user_order);
    assert_eq!(doc["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
    assert_eq!(
        doc["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        "existing-hook"
    );
    assert!(!removed.contains(&state));
    assert!(!o.home.join("stale").exists());
}
#[test]
fn hooks_follow_the_installing_shells_agent_variables() {
    let temp = tempfile::tempdir().unwrap();
    let mut o = options(temp.path());
    o.agent_env = json!({});
    let plan = install::plan_install(&o).unwrap();
    for hooks in [".codex/hooks.json", ".claude/settings.json"] {
        assert!(plan.contains_key(&o.home.join(hooks)), "{hooks}");
    }
    let cfg: Value =
        serde_json::from_slice(&plan[&o.config_root.join("hc-resume/config.json")].0).unwrap();
    assert!(cfg.get("claude_home").is_none() && cfg.get("codex_home").is_none());
}
#[test]
fn dry_run_creates_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let mut o = options(&temp.path().join("home"));
    o.config_root = temp.path().join("config");
    configure(&o);
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &o.state_root.join("hc-resume"), true).unwrap();
    assert!(!o.home.exists());
}
#[test]
fn custom_shell_and_edited_managed_shell_are_protected() {
    let temp = tempfile::tempdir().unwrap();
    let o = options(temp.path());
    configure(&o);
    let core = o.config_root.join("herdr-core/config.toml");
    fs::create_dir_all(core.parent().unwrap()).unwrap();
    fs::write(&core, "shell = [\"zsh\"]\n").unwrap();
    assert!(install::plan_install(&o)
        .unwrap_err()
        .to_string()
        .contains("custom shell"));
    assert!(!o.home.join(".local").exists());
    fs::write(&core, "").unwrap();
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &o.state_root.join("hc-resume"), false).unwrap();
    fs::write(&core, "shell = [\"edited\"]\n").unwrap();
    assert!(install::plan_uninstall(&o.state_root.join("hc-resume/install.json")).is_err());
}
#[test]
fn shell_quoting_keeps_plain_paths_and_escapes_quotes() {
    assert_eq!(
        install::shell_quote("/home/me/.local/bin/hc-resume"),
        "/home/me/.local/bin/hc-resume"
    );
    assert_eq!(install::shell_quote("a'b"), "'a'\"'\"'b'");
}

#[test]
fn failed_install_does_not_publish_shell_and_uninstall_can_resume() {
    let temp = tempfile::tempdir().unwrap();
    let o = options(temp.path());
    configure(&o);
    let state = o.state_root.join("hc-resume");
    let core = o.config_root.join("herdr-core/config.toml");
    fs::create_dir_all(core.parent().unwrap()).unwrap();
    fs::write(&core, "notes = false\n").unwrap();
    // Deterministic write failure, including when tests run as root.
    fs::create_dir_all(o.home.join(".local")).unwrap();
    fs::write(o.home.join(".local/bin"), "obstruction").unwrap();
    let plan = install::plan_install(&o).unwrap();
    assert!(install::apply_plan(&plan, &state, false).is_err());
    assert_eq!(fs::read_to_string(&core).unwrap(), "notes = false\n");
    assert!(!state.join("install.json").exists());
    fs::remove_file(o.home.join(".local/bin")).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    let manifest = state.join("install.json");
    let (plan, remove) = install::plan_uninstall(&manifest).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    // Simulate interruption after settings and the launcher have been removed.
    assert_eq!(remove.last(), Some(&manifest));
    fs::remove_file(&remove[0]).unwrap();
    let (retry, remaining) = install::plan_uninstall(&manifest).unwrap();
    install::apply_plan(&retry, &state, false).unwrap();
    for path in remaining {
        if path.exists() {
            fs::remove_file(path).unwrap();
        }
    }
    assert_eq!(fs::read_to_string(&core).unwrap(), "notes = false\n");
}

#[test]
fn reinstall_replaces_stale_managed_hook_and_keeps_others() {
    let temp = tempfile::tempdir().unwrap();
    let o = options(temp.path());
    configure(&o);
    let state = o.state_root.join("hc-resume");
    install::apply_plan(&install::plan_install(&o).unwrap(), &state, false).unwrap();
    let path = o.home.join("codex/hooks.json");
    let mut doc = read_json(&path).unwrap();
    let mut manifest = read_json(&state.join("install.json")).unwrap();
    let generated = doc["hooks"]["SessionStart"][0]["hooks"][0]["command"].clone();
    let stale = "/old/bin/hc-resume hook --agent codex";
    doc["hooks"]["SessionStart"][0]["hooks"][0]["command"] = json!(stale);
    doc["hooks"]["SessionStart"]
        .as_array_mut()
        .unwrap()
        .push(json!({"hooks":[{"command":"other","type":"command"}]}));
    for entry in manifest["hooks"].as_array_mut().unwrap() {
        if entry["path"] == json!(path) {
            entry["command"] = json!(stale);
        }
    }
    fs::write(&path, doc.to_string()).unwrap();
    fs::write(state.join("install.json"), manifest.to_string()).unwrap();
    let commands = |path: &std::path::Path| -> Vec<Value> {
        read_json(path).unwrap()["hooks"]["SessionStart"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["hooks"].as_array().unwrap().clone())
            .map(|h| h["command"].clone())
            .collect()
    };
    install::apply_plan(&install::plan_install(&o).unwrap(), &state, false).unwrap();
    assert_eq!(commands(&path), [json!("other"), generated.clone()]);

    let mut doc = read_json(&path).unwrap();
    let groups = doc["hooks"]["SessionStart"].as_array_mut().unwrap();
    groups.push(json!({"hooks":[{"command":generated,"type":"command"}]}));
    groups.push(json!({"hooks":[{"command":generated,"type":"command"}]}));
    fs::write(&path, doc.to_string()).unwrap();
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    assert_eq!(commands(&path), [json!("other"), generated.clone()]);
    assert_eq!(install::plan_install(&o).unwrap(), plan);
}
