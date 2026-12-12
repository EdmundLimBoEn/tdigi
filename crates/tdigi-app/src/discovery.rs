use std::path::{Path, PathBuf};

pub const BASENAME: &str = if cfg!(windows) { "jt9.exe" } else { "jt9" };

fn executable(path: &Path) -> Option<PathBuf> {
    let result = tdigi_core::decoder::probe_executable(&path.canonicalize().ok()?);
    #[cfg(test)]
    if let Err(error) = &result {
        eprintln!("{error}");
    }
    result.ok()
}

#[cfg(not(windows))]
fn standard_locations() -> Vec<PathBuf> {
    [
        #[cfg(target_os = "macos")]
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

#[cfg(windows)]
fn standard_locations() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
    };
    let mut roots = Vec::new();
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for view in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
            for (key, value) in [("WS", "LastInstallDir"), ("WS 3.2.0", "")] {
                let key = format!(r"Software\Uwe Risse, DG2YCB\{key}");
                if let Some(root) = registry_path(hive, &key, value, view) {
                    roots.push(root);
                }
            }
        }
    }
    roots.push(PathBuf::from(r"C:\WS\3.2.0"));
    let documents = documents_directory();
    if let Some(documents) = documents {
        roots.push(documents.join("WS").join("3.2.0"));
    }
    roots.push(PathBuf::from(r"C:\WSJT\wsjtx"));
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
    let mut seen = std::collections::HashSet::new();
    roots
        .into_iter()
        .filter(|root| root.is_absolute())
        .map(|root| root.join("bin"))
        .filter(|dir| seen.insert(dir.clone()))
        .collect()
}

#[cfg(windows)]
fn registry_path(
    hive: windows_sys::Win32::System::Registry::HKEY,
    key: &str,
    value: &str,
    view: u32,
) -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr::null_mut};
    use windows_sys::Win32::System::Registry::{RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let key = wide(key);
    let value = wide(value);
    let mut bytes = 0u32;
    let flags = view | RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    // Query the size first; RegGetValueW also expands environment variables.
    if unsafe {
        RegGetValueW(
            hive,
            key.as_ptr(),
            value.as_ptr(),
            flags,
            null_mut(),
            null_mut(),
            &mut bytes,
        )
    } != 0
        || bytes < 2
    {
        return None;
    }
    let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
    if unsafe {
        RegGetValueW(
            hive,
            key.as_ptr(),
            value.as_ptr(),
            flags,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    } != 0
    {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0)?;
    let path = PathBuf::from(OsString::from_wide(&buffer[..end]));
    path.is_absolute().then_some(path)
}

#[cfg(windows)]
fn documents_directory() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr::null_mut};
    use windows_sys::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath},
    };
    let mut path = null_mut();
    if unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, 0, null_mut(), &mut path) } < 0
        || path.is_null()
    {
        return None;
    }
    // The successful API call returns an allocated NUL-terminated UTF-16 path.
    let result = unsafe {
        let len = (0..).find(|&i| *path.add(i) == 0).unwrap();
        let result = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(path, len)));
        CoTaskMemFree(path.cast());
        result
    };
    Some(result)
}

pub fn discover(
    resource: &Path,
    path: impl IntoIterator<Item = PathBuf>,
    fallback: Option<&Path>,
) -> tdigi_core::Result<PathBuf> {
    discover_with_locations(resource, path, standard_locations, fallback)
}

fn discover_with_locations(
    resource: &Path,
    path: impl IntoIterator<Item = PathBuf>,
    standard: impl FnOnce() -> Vec<PathBuf>,
    fallback: Option<&Path>,
) -> tdigi_core::Result<PathBuf> {
    let bundled = resource.join("decoders/ws").join(BASENAME);
    executable(&bundled)
        .or_else(|| {
            path.into_iter()
                .filter(|dir| !dir.as_os_str().is_empty()).find_map(|dir| executable(&dir.join(BASENAME)))
        })
        .or_else(|| standard().into_iter().filter(|dir| !dir.as_os_str().is_empty()).find_map(|dir| executable(&dir.join(BASENAME))))
        .or_else(|| fallback.filter(|p| p.is_absolute()).and_then(executable))
        .ok_or_else(|| {
            "jt9 not found: install WSJT-X (https://wsjt.sourceforge.io/wsjtx.html), then add its bin directory to PATH or supply the absolute jt9 path in Settings".into()
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    #[cfg(target_os = "macos")]
    #[test]
    fn packaged_decoder() {
        let Some(root) = std::env::var_os("TDIGI_TEST_RESOURCES") else {
            return;
        };
        let root = Path::new(&root);
        assert_eq!(
            discover_with_locations(root, [], Vec::new, None).unwrap(),
            root.join("decoders/ws/jt9").canonicalize().unwrap()
        );
    }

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
            discover_with_locations(&resources, [bad_bin.clone(), bin], Vec::new, None).unwrap(),
            good
        );
        assert!(discover_with_locations(&resources, [bad_bin], Vec::new, None).is_err());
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
            discover_with_locations(&resources, path(), Vec::new, Some(&fallback)).unwrap(),
            fallback
        );
        let standard = create(&root.join("standard").join(BASENAME));
        assert_eq!(
            discover_with_locations(
                &resources,
                path(),
                || vec![standard.parent().unwrap().to_owned()],
                Some(&fallback)
            )
            .unwrap(),
            standard
        );
        let system = create(&bin.join(BASENAME));
        assert_eq!(
            discover_with_locations(&resources, path(), Vec::new, Some(&fallback)).unwrap(),
            system
        );
        let bundled = create(&resources.join("decoders/ws").join(BASENAME));
        assert_eq!(
            discover_with_locations(&resources, path(), Vec::new, Some(&fallback)).unwrap(),
            bundled
        );
        fs::remove_file(&bundled).unwrap();
        fs::write(&bundled, b"not an executable").unwrap();
        assert_eq!(
            discover_with_locations(&resources, path(), Vec::new, Some(&fallback)).unwrap(),
            system
        );
        fs::remove_file(system).unwrap();
        assert!(
            discover_with_locations(&resources, path(), Vec::new, Some(Path::new(BASENAME)))
                .is_err()
        );
        assert!(discover_with_locations(&resources, path(), Vec::new, None).is_err());
    }
}
