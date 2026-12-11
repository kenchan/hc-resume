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
        binary: home.join("bin/hc-resume"),
        agents: vec![Harness::Codex, Harness::Claude],
        agent_env: json!({"CODEX_HOME":home.join("codex"),"CLAUDE_CONFIG_DIR":home.join("claude")}),
    }
}
/// An earlier version's config, which installation no longer reads or writes.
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
    let plan = install::plan_uninstall(&state.join("install.json")).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    let doc = read_json(&hooks).unwrap();
    assert_eq!(doc["model"], "custom");
    assert_eq!(key_order(&doc), user_order);
    assert_eq!(doc["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
    assert_eq!(
        doc["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        "existing-hook"
    );
    assert!(!o.home.join("stale").exists());
    assert_eq!(
        read_json(&o.config_root.join("hc-resume/config.json")).unwrap()["claude_home"],
        json!(o.home.join("stale"))
    );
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
    assert!(!plan.contains_key(&o.config_root.join("hc-resume/config.json")));
}
#[test]
fn dry_run_creates_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let mut o = options(&temp.path().join("home"));
    o.config_root = temp.path().join("config");
    let plan = install::plan_install(&o).unwrap();
    install::apply_plan(&plan, &o.state_root.join("hc-resume"), true).unwrap();
    assert!(!o.home.exists());
}
#[test]
fn custom_shell_and_edited_managed_shell_are_protected() {
    let temp = tempfile::tempdir().unwrap();
    let o = options(temp.path());
    let core = o.config_root.join("herdr-core/config.toml");
    fs::create_dir_all(core.parent().unwrap()).unwrap();
    fs::write(&core, "shell = [\"zsh\"]\n").unwrap();
    assert!(install::plan_install(&o)
        .unwrap_err()
        .to_string()
        .contains("custom shell"));
    assert!(!o.state_root.exists());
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
    let state = o.state_root.join("hc-resume");
    let core = o.config_root.join("herdr-core/config.toml");
    fs::create_dir_all(core.parent().unwrap()).unwrap();
    fs::write(&core, "notes = false\n").unwrap();
    // Deterministic write failure, including when tests run as root.
    fs::write(o.home.join("codex"), "obstruction").unwrap();
    let plan = install::plan_install(&o).unwrap();
    assert!(install::apply_plan(&plan, &state, false).is_err());
    assert_eq!(fs::read_to_string(&core).unwrap(), "notes = false\n");
    assert!(!state.join("install.json").exists());
    fs::remove_file(o.home.join("codex")).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    let manifest = state.join("install.json");
    let plan = install::plan_uninstall(&manifest).unwrap();
    install::apply_plan(&plan, &state, false).unwrap();
    // Interrupted before the manifest was removed: the same uninstall reruns.
    let retry = install::plan_uninstall(&manifest).unwrap();
    install::apply_plan(&retry, &state, false).unwrap();
    assert_eq!(fs::read_to_string(&core).unwrap(), "notes = false\n");
}

#[test]
fn reinstall_replaces_stale_managed_hook_and_keeps_others() {
    let temp = tempfile::tempdir().unwrap();
    let o = options(temp.path());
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

#[test]
fn install_references_the_hc_resume_that_path_finds() {
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("store/hc-resume");
    let other = temp.path().join("other/hc-resume");
    for p in [&real, &other] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "#!/bin/sh\n").unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let profile = temp.path().join("profile");
    fs::create_dir(&profile).unwrap();
    std::os::unix::fs::symlink(&real, profile.join("hc-resume")).unwrap();
    let search =
        std::env::join_paths(["relative", "/nonexistent", profile.to_str().unwrap()]).unwrap();
    // The symlink on PATH is kept, not the target an upgrade may remove.
    assert_eq!(
        install::find_on_path(&search, &real).unwrap(),
        profile.join("hc-resume")
    );
    let err = install::find_on_path(&search, &other)
        .unwrap_err()
        .to_string();
    assert!(err.contains("not this executable"), "{err}");
    let err = install::find_on_path("/nonexistent".as_ref(), &real)
        .unwrap_err()
        .to_string();
    assert!(err.contains("not on PATH"), "{err}");
}
