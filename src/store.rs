use crate::{read_json, text};
use anyhow::{bail, Result};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Store {
    pub dir: PathBuf,
}
pub struct Lock(File);
impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: valid owned fd; flock has no memory operands.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}
impl Store {
    pub fn lock(&self) -> Result<Lock> {
        fs::create_dir_all(&self.dir)?;
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.dir.join("lock"))?;
        // SAFETY: valid owned fd; blocking lock is released by RAII.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Lock(file))
    }
    /// Records live under their core's ID: each core numbers its terminals
    /// from `t1`, and cores can share one state directory.
    pub fn path(&self, core: &str, id: &str) -> Result<PathBuf> {
        if core.is_empty()
            || !core
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            bail!("invalid core ID");
        }
        if !id.starts_with('t')
            || id.len() < 2
            || !id[1..]
                .bytes()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
        {
            bail!("only local terminal IDs are supported");
        }
        Ok(self.dir.join(core).join(format!("{id}.json")))
    }
    pub fn read(&self, core: &str, id: &str) -> Result<Option<Value>> {
        let path = self.path(core, id)?;
        match read_json(&path) {
            Ok(v) => Ok(Some(v)),
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
    pub fn save(&self, value: &Value) -> Result<()> {
        let path = self.path(text(value, "core_id")?, text(value, "terminal")?)?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::set_permissions(path.parent().unwrap(), fs::Permissions::from_mode(0o700))?;
        atomic_write(&path, &serde_json::to_vec_pretty(value)?, 0o600)
    }
    pub fn records(&self) -> Result<Vec<Value>> {
        let mut paths = Vec::new();
        for core in fs::read_dir(&self.dir)? {
            let core = core?.path();
            if !core.is_dir() {
                continue;
            }
            paths.extend(
                fs::read_dir(&core)?
                    .filter_map(|x| x.ok().map(|e| e.path()))
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with('t') && n.ends_with(".json"))
                    }),
            );
        }
        paths.sort();
        paths.iter().map(|p| read_json(p)).collect()
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("missing parent"))?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}
