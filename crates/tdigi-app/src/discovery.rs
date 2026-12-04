use std::path::{Path, PathBuf};

pub const BASENAME: &str = if cfg!(windows) { "jt9.exe" } else { "jt9" };

fn executable(path: &Path) -> Option<PathBuf> {
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    tdigi_core::decoder::resolve_executable(&path.canonicalize().ok()?).ok()
}

pub fn discover(
    resource: &Path,
    path: impl IntoIterator<Item = PathBuf>,
    fallback: Option<&Path>,
) -> tdigi_core::Result<PathBuf> {
    let bundled = resource.join("decoders/wsjtx").join(BASENAME);
    executable(&bundled)
        .or_else(|| {
            path.into_iter()
                .find_map(|dir| executable(&dir.join(BASENAME)))
        })
        .or_else(|| fallback.filter(|p| p.is_absolute()).and_then(executable))
        .ok_or_else(|| {
            "jt9 not found: install WSJT-X or supply an absolute custom fallback path".into()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn create(path: &Path) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.canonicalize().unwrap()
    }

    #[test]
    fn bundled_then_path_then_absolute_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let resources = root.join("resource dir");
        let bin = root.join("path with spaces");
        let fallback = create(&root.join("custom path").join(BASENAME));
        let path = || [root.join("absent"), bin.clone()];
        assert_eq!(
            discover(&resources, path(), Some(&fallback)).unwrap(),
            fallback
        );
        let system = create(&bin.join(BASENAME));
        assert_eq!(
            discover(&resources, path(), Some(&fallback)).unwrap(),
            system
        );
        let bundled = create(&resources.join("decoders/wsjtx").join(BASENAME));
        assert_eq!(
            discover(&resources, path(), Some(&fallback)).unwrap(),
            bundled
        );
        fs::remove_file(bundled).unwrap();
        fs::remove_file(system).unwrap();
        assert!(discover(&resources, path(), Some(Path::new(BASENAME))).is_err());
        assert!(discover(&resources, path(), None).is_err());
    }
}
