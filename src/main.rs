use anyhow::{bail, Result};
use clap::{Args, Parser, Subcommand};
use hc_resume::{
    config_path,
    harness::{program_name, Harness},
    home, install, read_json, runtime, state_path,
    store::Store,
    string,
};
use std::{collections::BTreeMap, env, fs, path::PathBuf};
#[derive(Parser)]
#[command(
    version,
    about = "Restore exact agent conversations in kept herdr-core terminals (Linux)"
)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    Daemon,
    Shell,
    Status,
    Check,
    Harnesses,
    Hook {
        #[arg(long, default_value = "codex")]
        agent: String,
    },
    Record {
        #[arg(long, default_value = "codex")]
        agent: String,
        terminal: String,
        session: String,
    },
    Forget {
        terminal: String,
    },
    Install(Install),
    Uninstall {
        #[arg(long)]
        dry_run: bool,
    },
}
#[derive(Args)]
struct Install {
    #[arg(long,num_args=1..,default_values=["codex","claude"])]
    agents: Vec<String>,
    #[arg(long)]
    hc: Option<String>,
    #[arg(long)]
    codex: Option<String>,
    #[arg(long)]
    claude: Option<String>,
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    enable: bool,
}
fn run(action: Action) -> Result<()> {
    let store = Store { dir: state_path()? };
    match action {
        Action::Harnesses => {
            println!("claude\tClaude Code interactive sessions\ncodex\tCodex interactive sessions");
            Ok(())
        }
        Action::Status => {
            let _lock = store.lock()?;
            for r in store.records()? {
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    string(&r, "terminal"),
                    string(&r, "status"),
                    program_name(&r),
                    string(&r, "session"),
                    string(&r, "cwd")
                );
            }
            Ok(())
        }
        Action::Forget { terminal } => {
            let _lock = store.lock()?;
            if let Some(mut r) = store.read(&terminal)? {
                runtime::close_record(&store, &mut r, "user disabled recovery")?;
            }
            Ok(())
        }
        Action::Shell => runtime::shell(config_path().and_then(|p| read_json(&p)), &store),
        Action::Install(args) => {
            if unsafe { libc::geteuid() } == 0 {
                bail!("run as your normal user, not with sudo");
            }
            let home = home()?;
            let config_root = env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or(home.join(".config"));
            let state_root = env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .unwrap_or(home.join(".local/state"));
            let runtime =
                env::var_os("XDG_RUNTIME_DIR")
                    .map(PathBuf::from)
                    .unwrap_or(PathBuf::from(format!("/run/user/{}", unsafe {
                        libc::getuid()
                    })));
            let binaries: BTreeMap<_, _> = [
                ("hc", args.hc),
                ("codex", args.codex),
                ("claude", args.claude),
            ]
            .into_iter()
            .filter_map(|(k, v)| v.map(|v| (k.into(), v)))
            .collect();
            let opts = install::Options {
                home,
                config_root,
                state_root: state_root.clone(),
                runtime,
                source: env::current_exe()?,
                agents: args
                    .agents
                    .iter()
                    .map(|s| Harness::parse(s))
                    .collect::<Result<_>>()?,
                binaries,
            };
            let plan = install::plan_install(&opts)?;
            install::apply_plan(&plan, &state_root.join("hc-resume"), args.dry_run)?;
            if args.enable && !args.dry_run {
                install::systemctl(&["daemon-reload"])?;
                install::systemctl(&[
                    "enable",
                    "--now",
                    "hc-resume-core.service",
                    "hc-resume.service",
                ])?;
            }
            Ok(())
        }
        Action::Uninstall { dry_run } => {
            if unsafe { libc::geteuid() } == 0 {
                bail!("run as your normal user, not with sudo");
            }
            let manifest = store.dir.join("install.json");
            let (plan, remove) = install::plan_uninstall(&manifest)?;
            if !dry_run {
                // A previous attempt may already have removed some unit files.
                let units: Vec<&str> = remove
                    .iter()
                    .filter(|p| p.extension().is_some_and(|e| e == "service") && p.exists())
                    .filter_map(|p| p.file_name().and_then(|s| s.to_str()))
                    .collect();
                if !units.is_empty() {
                    let mut args = vec!["disable", "--now"];
                    args.extend(units);
                    install::systemctl(&args)?;
                }
            }
            install::apply_plan(&plan, &store.dir, dry_run)?;
            for p in remove.iter().filter(|p| **p != manifest) {
                println!(
                    "{} {}",
                    if dry_run { "would remove" } else { "remove" },
                    p.display()
                );
                if !dry_run && p.exists() {
                    fs::remove_file(p)?;
                }
            }
            if !dry_run {
                install::systemctl(&["daemon-reload"])?;
                fs::remove_file(&manifest)?;
            } else {
                println!("would remove {}", manifest.display());
            }
            Ok(())
        }
        other => {
            let cfg = read_json(&config_path()?)?;
            match other {
                Action::Daemon => runtime::daemon(&cfg, &store),
                Action::Check => runtime::reconcile(&cfg, &store),
                Action::Hook { agent } => runtime::hook(&cfg, &store, Harness::parse(&agent)?),
                Action::Record {
                    agent,
                    terminal,
                    session,
                } => runtime::register(
                    &cfg,
                    &store,
                    runtime::Registration {
                        terminal: &terminal,
                        session: &session,
                        transcript: None,
                        cwd: None,
                        hook: false,
                        harness: Harness::parse(&agent)?,
                    },
                ),
                _ => unreachable!(),
            }
        }
    }
}
fn main() {
    let cli = Cli::parse();
    let hook = matches!(&cli.command, Action::Hook { .. });
    if let Err(e) = run(cli.command) {
        runtime::log(e);
        std::process::exit(if hook { 0 } else { 1 });
    }
}
