// No message body or recipient is written to disk. Each random receipt is
// bound to one verified in-memory draft. Restart invalidates that binding.
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
pub fn token() -> Result<String> {
    let mut b = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(format!("{:032x}", u128::from_be_bytes(b)))
}
pub fn directory() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("HOME").context("missing home")?)
            .join(".local/state/sidehand/effects"),
    )
}
pub struct Claim(File);
impl Claim {
    pub fn begin(dir: &Path, id: &str) -> Result<Self> {
        ensure!(
            id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid receipt"
        );
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(id))
            .context("Possible previous dispatch. Check history. No retry.")?;
        file.write_all(b"pending\n")?;
        file.sync_all()?;
        File::open(dir)?.sync_all()?;
        Ok(Self(file))
    }
    pub fn verified(mut self) -> Result<()> {
        self.0.write_all(b"verified\n")?;
        self.0.sync_all()?;
        Ok(())
    }
}
pub fn unresolved() -> Result<usize> {
    let dir = directory()?;
    if !dir.exists() {
        return Ok(0);
    }
    let mut n = 0;
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        if p.is_file() && !fs::read(p)?.ends_with(b"verified\n") {
            n += 1
        }
    }
    Ok(n)
}
#[test]
fn lost_ack_cannot_resend() {
    let dir = std::env::temp_dir().join(token().unwrap());
    let id = token().unwrap();
    drop(Claim::begin(&dir, &id).unwrap());
    assert!(Claim::begin(&dir, &id).is_err());
    let other = token().unwrap();
    Claim::begin(&dir, &other).unwrap().verified().unwrap();
    assert!(Claim::begin(&dir, &other).is_err());
    fs::remove_dir_all(dir).unwrap()
}
