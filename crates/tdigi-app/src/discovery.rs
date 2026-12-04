use std::path::{Path, PathBuf};

pub const BASENAME: &str = if cfg!(windows) { "jt9.exe" } else { "jt9" };

fn executable(path: &Path) -> Option<PathBuf> {
    tdigi_core::decoder::probe_executable(&path.canonicalize().ok()?).ok()
}

fn standard_locations() -> Vec<PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut roots = vec![PathBuf::from(r"C:\WSJT\wsjtx")];
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(var) {
            let root = PathBuf::from(root);
            roots.extend([
                root.join("wsjtx"),
                root.join("WSJT").join("wsjtx"),
                root.join("Programs").join("wsjtx"),
            ]);
        }
    }
    roots.into_iter().map(|root| root.join("bin")).collect()
}

pub fn discover(
    resource: &Path,
    path: impl IntoIterator<Item = PathBuf>,
    fallback: Option<&Path>,
) -> tdigi_core::Result<PathBuf> {
    discover_with_locations(resource, path, standard_locations(), fallback)
}

fn discover_with_locations(
    resource: &Path,
    path: impl IntoIterator<Item = PathBuf>,
    standard: impl IntoIterator<Item = PathBuf>,
    fallback: Option<&Path>,
) -> tdigi_core::Result<PathBuf> {
    let bundled = resource.join("decoders/wsjtx").join(BASENAME);
    executable(&bundled)
        .or_else(|| {
            path.into_iter()
                .find_map(|dir| executable(&dir.join(BASENAME)))
        })
        .or_else(|| standard.into_iter().find_map(|dir| executable(&dir.join(BASENAME))))
        .or_else(|| fallback.filter(|p| p.is_absolute()).and_then(executable))
        .ok_or_else(|| {
            "jt9 not found: install WSJT-X (https://wsjt.sourceforge.io/wsjtx.html), then add its bin directory to PATH or supply the absolute jt9 path in Settings".into()
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    pub(crate) fn create(path: &Path) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        #[cfg(windows)]
        fs::copy(std::env::current_exe().unwrap(), path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.canonicalize().unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn skips_wrapper_with_non_executable_interpreter() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let resources = temp.path().join("resources");
        let bad_bin = temp.path().join("bad-bin");
        let bad = bad_bin.join(BASENAME);
        create(&bad);
        let interpreter = temp.path().join("interpreter");
        fs::write(&interpreter, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&interpreter, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(&bad, format!("#!{}\n", interpreter.display())).unwrap();
        let bin = temp.path().join("bin");
        let good = create(&bin.join(BASENAME));
        assert_eq!(
            discover_with_locations(&resources, [bad_bin.clone(), bin], [], None).unwrap(),
            good
        );
        assert!(discover_with_locations(&resources, [bad_bin], [], None).is_err());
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
            discover_with_locations(&resources, path(), [], Some(&fallback)).unwrap(),
            fallback
        );
        let standard = create(&root.join("standard").join(BASENAME));
        assert_eq!(
            discover_with_locations(
                &resources,
                path(),
                [standard.parent().unwrap().to_owned()],
                Some(&fallback)
            )
            .unwrap(),
            standard
        );
        let system = create(&bin.join(BASENAME));
        assert_eq!(
            discover_with_locations(&resources, path(), [], Some(&fallback)).unwrap(),
            system
        );
        let bundled = create(&resources.join("decoders/wsjtx").join(BASENAME));
        assert_eq!(
            discover_with_locations(&resources, path(), [], Some(&fallback)).unwrap(),
            bundled
        );
        fs::remove_file(&bundled).unwrap();
        fs::write(&bundled, b"not an executable").unwrap();
        assert_eq!(
            discover_with_locations(&resources, path(), [], Some(&fallback)).unwrap(),
            system
        );
        fs::remove_file(system).unwrap();
        assert!(
            discover_with_locations(&resources, path(), [], Some(Path::new(BASENAME))).is_err()
        );
        assert!(discover_with_locations(&resources, path(), [], None).is_err());
    }
}
