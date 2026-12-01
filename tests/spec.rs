use hc_resume::{
    harness::{record_harness, Harness},
    runtime::{recovery_eligible, settle_record},
    store::Store,
};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
};
const SID: &str = "11111111-1111-1111-1111-111111111111";
#[test]
fn shared_eligibility_spec() {
    let cases: Value = serde_json::from_str(include_str!("spec/recovery.json")).unwrap();
    for c in cases["eligibility"].as_array().unwrap() {
        assert_eq!(
            recovery_eligible(&c["record"], &c["terminal"], &c["identity"]),
            c["expected"].as_bool().unwrap(),
            "{}",
            c["name"]
        );
    }
}
#[test]
fn settle_spec() {
    let cases: Value = serde_json::from_str(include_str!("spec/recovery.json")).unwrap();
    for c in cases["settle"].as_array().unwrap() {
        let mut r = c["record"].clone();
        if settle_record(
            &mut r,
            c["root"].as_str().unwrap(),
            c["exit_status"].as_i64().unwrap() as i32,
        )
        .is_some()
        {
            r["status"] = json!("closed");
        }
        assert_eq!(r["status"], c["status"], "{}", c["name"]);
        assert_eq!(r["agent_exit"], c["agent_exit"], "{}", c["name"]);
    }
}
#[test]
fn a_stopped_job_is_not_an_agent_exit() {
    for sig in [libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU] {
        let mut r = json!({"status":"active","root":"10-1"});
        assert!(settle_record(&mut r, "10-1", 128 + sig).is_none());
        assert!(r["agent_exit"].is_null(), "{sig}");
    }
}
#[test]
fn private_atomic_store_and_local_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store {
        dir: tmp.path().join("records"),
    };
    let _lock = store.lock().unwrap();
    let r = json!({"core_id":"c1","terminal":"t1","status":"active","session":SID});
    let other = json!({"core_id":"c2","terminal":"t1","status":"active","session":SID});
    store.save(&r).unwrap();
    store.save(&other).unwrap();
    assert_eq!(store.read("c1", "t1").unwrap(), Some(r.clone()));
    assert_eq!(
        fs::metadata(store.path("c1", "t1").unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&store.dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for id in ["../x", "remote/t1", "t1;echo bad", "t", "tあ"] {
        assert!(store.path("c1", id).is_err());
    }
    for core in ["", "..", "a/b"] {
        assert!(store.path(core, "t1").is_err());
    }
    assert_eq!(store.records().unwrap(), vec![r, other]);
    assert!(store.read("c1", "t2").unwrap().is_none());
}
#[test]
fn harness_detection_and_exact_resume() {
    for (h, args, expected) in [
        (Harness::Codex, vec!["/usr/bin/codex"], true),
        (Harness::Codex, vec!["codex", "exec"], false),
        (Harness::Claude, vec!["/home/me/.local/bin/claude"], true),
        (
            Harness::Claude,
            vec![
                "node",
                "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
            ],
            true,
        ),
        (Harness::Claude, vec!["node", "/tmp/cli.js"], false),
        (Harness::Claude, vec!["claude", "-p", "task"], false),
        (Harness::Claude, vec!["claude", "--print=task"], false),
        (
            Harness::Claude,
            vec!["claude", "--no-session-persistence"],
            false,
        ),
    ] {
        assert_eq!(
            h.matches(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
            expected,
            "{args:?}"
        );
    }
    let cfg = json!({"codex":"/bin/codex","claude":"/bin/claude"});
    assert_eq!(
        record_harness(&json!({"program":"codex","session":SID})).unwrap(),
        Harness::Codex
    );
    assert!(record_harness(&json!({"session":SID})).is_err());
    assert!(Harness::Codex
        .resume(&json!({"codex":"tools/codex"}), SID)
        .is_err());
    assert_eq!(
        Harness::Codex.resume(&cfg, SID).unwrap(),
        vec!["/bin/codex", "--no-daemon", "resume", SID]
    );
    assert_eq!(
        Harness::Claude.resume(&cfg, SID).unwrap(),
        vec!["/bin/claude", "--resume", SID]
    );
    assert!(Harness::Claude.resume(&cfg, "--continue").is_err());
    assert!(Harness::parse("../../plugin").is_err());
}
#[test]
fn codex_transcript_must_match_interactive_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("sessions");
    fs::create_dir(&dir).unwrap();
    let path = dir.join(format!("rollout-{SID}.jsonl"));
    let cfg = json!({"codex_home":tmp.path()});
    for (source, id, valid) in [
        ("cli", SID, true),
        ("vscode", SID, true),
        ("exec", SID, false),
        ("cli", "different", false),
    ] {
        fs::write(
            &path,
            json!({"type":"session_meta","payload":{"id":id,"source":source,"cwd":"/tmp"}})
                .to_string()
                + "\n",
        )
        .unwrap();
        assert_eq!(
            Harness::Codex.transcript(&cfg, SID, None, false).is_ok(),
            valid
        );
    }
}
#[test]
fn claude_pending_main_transcript_and_containment() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects/-test");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{SID}.jsonl"));
    let cfg = json!({"claude_home":tmp.path()});
    let supplied = path.to_str();
    assert!(Harness::Claude
        .transcript(&cfg, SID, supplied, true)
        .is_ok());
    assert!(Harness::Claude
        .transcript(&cfg, SID, supplied, false)
        .is_err());
    fs::write(&path, "").unwrap();
    assert!(Harness::Claude
        .transcript(&cfg, SID, supplied, true)
        .is_ok());
    fs::write(
        &path,
        format!(
            "{{\"type\":\"file-history-snapshot\"}}\n{}\n",
            json!({"sessionId":SID,"cwd":"/tmp","isSidechain":false})
        ),
    )
    .unwrap();
    assert_eq!(
        Harness::Claude
            .transcript(&cfg, SID, supplied, false)
            .unwrap()
            .1["cwd"],
        "/tmp"
    );
    fs::write(
        &path,
        json!({"sessionId":SID,"isSidechain":true}).to_string(),
    )
    .unwrap();
    assert!(Harness::Claude
        .transcript(&cfg, SID, supplied, false)
        .is_err());
    for p in [
        dir.join("subagents").join(format!("{SID}.jsonl")),
        tmp.path().join(format!("{SID}.jsonl")),
    ] {
        assert!(Harness::Claude
            .transcript(&cfg, SID, p.to_str(), true)
            .is_err());
    }
    fs::remove_file(&path).unwrap();
    let outside = tmp.path().join("outside");
    fs::write(&outside, json!({"sessionId":SID}).to_string()).unwrap();
    symlink(outside, &path).unwrap();
    assert!(Harness::Claude
        .transcript(&cfg, SID, supplied, false)
        .is_err());
}

#[test]
fn inherited_codex_session_cannot_replace_parent_and_policies_are_adapter_owned() {
    let payload = json!({"hook_event_name":"SessionStart","session_id":SID});
    assert!(Harness::Codex.accepts_hook(&payload, None));
    assert!(Harness::Codex.accepts_hook(&payload, Some(SID)));
    assert!(!Harness::Codex.accepts_hook(&payload, Some("other-thread")));
    assert!(Harness::Claude.accepts_hook(&payload, Some("inherited-codex-thread")));
    assert!(!Harness::Claude.accepts_hook(&json!({"hook_event_name":"Stop"}), None));
    for (source, fresh) in [("startup", true), ("resume", false), ("clear", false)] {
        let payload = json!({"hook_event_name":"SessionStart","source":source});
        assert_eq!(Harness::Claude.fresh_start(&payload), fresh, "{source}");
    }
    assert!(!Harness::Codex.fresh_start(&json!({"source":"startup"})));
}
