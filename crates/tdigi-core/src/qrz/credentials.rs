use super::{Error, native_delete_key, native_load_key, native_save_key, validate_key};
#[cfg(unix)]
use std::io::Write;
use std::{fs, io::Read, path::PathBuf};
use zeroize::Zeroizing;

fn path() -> Result<PathBuf, Error> {
    Ok(dirs::config_dir()
        .ok_or(Error::Keychain)?
        .join("org.tdigi.desktop/qrz.key"))
}

pub fn file_key() -> bool {
    path().is_ok_and(|p| p.is_file())
}

pub fn load_key() -> Result<Option<Zeroizing<String>>, Error> {
    if !file_key() {
        return native_load_key();
    }
    let path = path()?;
    let (file, meta) = crate::regular_file::open(&path, "QRZ key").map_err(|_| Error::Keychain)?;
    if meta.len() > 256 || path.is_symlink() {
        return Err(Error::Keychain);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(Error::Keychain);
        }
    }
    let mut key = Zeroizing::new(String::new());
    file.take(257)
        .read_to_string(&mut key)
        .map_err(|_| Error::Keychain)?;
    validate_key(&key)?;
    Ok(Some(key))
}

pub fn save_key(key: &str) -> Result<(), Error> {
    validate_key(key)?;
    match native_save_key(key) {
        Ok(()) => remove_file(),
        #[cfg(unix)]
        Err(Error::Keychain) => save_file(&path()?, key).map_err(|_| Error::Keychain),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
fn save_file(path: &std::path::Path, key: &str) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(key.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

fn remove_file() -> Result<(), Error> {
    match fs::remove_file(path()?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Error::Keychain),
    }
}

pub fn delete_key() -> Result<(), Error> {
    let native = native_delete_key();
    remove_file()?;
    native
}

pub fn saved_key() -> Result<Zeroizing<String>, String> {
    load_key()
        .map_err(super::message)?
        .ok_or_else(|| "No key saved. Enter a QRZ API key.".into())
}

#[cfg(all(unix, test))]
#[test]
fn fallback_is_private_even_when_replacing_a_file() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("qrz.key");
    fs::write(&target, "old").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
    save_file(&target, "replacement").unwrap();
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(target).unwrap(), "replacement");
}
