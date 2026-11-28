#[cfg(not(target_os = "linux"))]
compile_error!("hc-resume currently supports Linux only");

pub mod harness;
pub mod install;
pub mod runtime;
pub mod shell_init;
pub mod store;

use anyhow::{anyhow, Result};
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing string: {key}"))
}
pub fn string(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_owned()
}
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
pub fn read_json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
pub fn home() -> Result<PathBuf> {
    Ok(env::var_os("HOME")
        .ok_or_else(|| anyhow!("HOME is unset"))?
        .into())
}
pub fn config_path() -> Result<PathBuf> {
    Ok(env::var_os("HC_RESUME_CONFIG")
        .map(PathBuf::from)
        .unwrap_or(
            env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or(home()?.join(".config"))
                .join("hc-resume/config.json"),
        ))
}
pub fn state_path() -> Result<PathBuf> {
    Ok(env::var_os("HC_RESUME_STATE").map(PathBuf::from).unwrap_or(
        env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or(home()?.join(".local/state"))
            .join("hc-resume"),
    ))
}
