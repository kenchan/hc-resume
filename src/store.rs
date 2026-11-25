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
    pub fn path(&self, id: &str) -> Result<PathBuf> {
        if !id.starts_with('t')
            || id.len() < 2
            || !id[1..]
                .bytes()
                .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
        {
            bail!("only local terminal IDs are supported");
        }
        Ok(self.dir.join(format!("{id}.json")))
    }
    pub fn read(&self, id: &str) -> Result<Option<Value>> {
        let path = self.path(id)?;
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
        atomic_write(
            &self.path(text(value, "terminal")?)?,
            &serde_json::to_vec_pretty(value)?,
            0o600,
        )
    }
    pub fn records(&self) -> Result<Vec<Value>> {
        let mut paths = fs::read_dir(&self.dir)?
            .filter_map(|x| x.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('t') && n.ends_with(".json"))
            })
            .collect::<Vec<_>>();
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
