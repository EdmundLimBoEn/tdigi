use std::path::{Path, PathBuf};
use tdigi_core::{Cancel, Cancelled};

pub const BASENAME: &str = if cfg!(windows) { "jt9.exe" } else { "jt9" };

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
    cancel: &Cancel,
) -> tdigi_core::Result<PathBuf> {
    discover_with_locations(resource, path, standard_locations, fallback, cancel)
}

fn discover_with_locations(
    resource: &Path,
    path: impl IntoIterator<Item = PathBuf>,
    standard: impl FnOnce() -> Vec<PathBuf>,
    fallback: Option<&Path>,
    cancel: &Cancel,
) -> tdigi_core::Result<PathBuf> {
    // Exhausting PATH and looking up the platform defaults can happen in
    // the same call to next(). Do not start a second lookup after Stop.
    let standard = || {
        if cancel.is_cancelled() {
            Vec::new()
        } else {
            standard()
        }
    };
    let mut candidates = std::iter::once(resource.join("decoders/ws"))
        .chain(path)
        .chain(std::iter::once_with(standard).flatten())
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(BASENAME))
        .chain(fallback.filter(|p| p.is_absolute()).map(Path::to_owned));
    while !cancel.is_cancelled() {
        let next = candidates.next();
        if cancel.is_cancelled() {
            break;
        }
        let Some(candidate) = next else {
            return Err("jt9 not found: install WSJT-X (https://wsjt.sourceforge.io/wsjtx.html), then add its bin directory to PATH or supply the absolute jt9 path in Settings".into());
        };
        let Ok(path) = candidate.canonicalize() else {
            continue;
        };
        match tdigi_core::decoder::probe_executable_cancellable(&path, cancel) {
            Ok(path) => return Ok(path),
            Err(error) if error.is::<Cancelled>() => return Err(error),
            Err(_error) => {
                #[cfg(test)]
                eprintln!("{_error}");
            }
        }
    }
    Err(Cancelled.into())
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
            discover_with_locations(root, [], Vec::new, None, &Cancel::new()).unwrap(),
            root.join("decoders/ws/jt9").canonicalize().unwrap()
        );
    }

    #[cfg(windows)]
    pub(crate) fn create(path: &Path) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(std::env::current_exe().unwrap(), path).unwrap();
        path.canonicalize().unwrap()
    }

    #[cfg(unix)]
    pub(crate) fn create(path: &Path) -> PathBuf {
        script(path, "#!/bin/sh\nexit 0\n")
    }

    #[cfg(unix)]
    fn script(path: &Path, contents: &str) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        crate::test_script::write(path, contents);
        path.canonicalize().unwrap()
    }

    #[cfg(unix)]
    pub(crate) fn stalled_probe(resource: &Path) -> PathBuf {
        let path = script(
            &resource.join("decoders/ws").join(BASENAME),
            "#!/bin/sh\n: > \"$0.ready\"\nexec sleep 30\n",
        );
        path.with_extension("ready")
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_probe_stops_before_the_next_candidate() {
        use std::{
            thread,
            time::{Duration, Instant},
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let ready = stalled_probe(root);
        let bin = root.join("bin");
        let next = script(
            &bin.join(BASENAME),
            "#!/bin/sh\n: > \"$0.called\"\ntest \"$1\" = --help\n",
        );
        let called = next.with_extension("called");
        let discover = |cancel: &Cancel| {
            let path = std::iter::once_with(|| {
                assert!(!cancel.is_cancelled(), "searched PATH after Stop");
                bin.clone()
            });
            discover_with_locations(root, path, Vec::new, None, cancel)
        };
        let cancel = Cancel::new();
        thread::scope(|scope| {
            let worker = scope.spawn(|| discover(&cancel));
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ready.is_file() && !worker.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            let observed = ready.is_file();
            cancel.cancel();
            let result = worker.join().unwrap();
            assert!(observed, "probe did not start: {result:?}");
            assert!(!called.exists());
            assert!(result.unwrap_err().is::<Cancelled>());
        });

        crate::test_script::write(
            &root.join("decoders/ws").join(BASENAME),
            "#!/bin/sh\nexit 17\n",
        );
        assert_eq!(discover(&Cancel::new()).unwrap(), next);
        assert!(called.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn skips_wrapper_with_non_executable_interpreter() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let resources = temp.path().join("resources");
        let bad_bin = temp.path().join("bad-bin");
        let bad = bad_bin.join(BASENAME);
        let interpreter = temp.path().join("interpreter");
        fs::write(&interpreter, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&interpreter, fs::Permissions::from_mode(0o644)).unwrap();
        script(&bad, &format!("#!{}\n", interpreter.display()));
        let bin = temp.path().join("bin");
        let good = create(&bin.join(BASENAME));
        let cancel = Cancel::new();
        assert_eq!(
            discover_with_locations(&resources, [bad_bin.clone(), bin], Vec::new, None, &cancel)
                .unwrap(),
            good
        );
        assert!(discover_with_locations(&resources, [bad_bin], Vec::new, None, &cancel).is_err());
    }

    #[test]
    fn cancellation_during_location_search_precedes_a_missing_decoder() {
        let root = tempfile::tempdir().unwrap();
        let cancel = Cancel::new();
        let result = discover_with_locations(
            root.path(),
            [],
            || {
                cancel.cancel();
                Vec::new()
            },
            None,
            &cancel,
        );
        assert!(result.unwrap_err().is::<Cancelled>());
    }

    #[test]
    fn cancelled_path_search_does_not_open_the_standard_locations() {
        let root = tempfile::tempdir().unwrap();
        let cancel = Cancel::new();
        let path = std::iter::from_fn(|| {
            cancel.cancel();
            None
        });
        let result = discover_with_locations(
            root.path(),
            path,
            || panic!("queried the OS after cancellation"),
            None,
            &cancel,
        );
        assert!(result.unwrap_err().is::<Cancelled>());
    }

    #[test]
    fn bundled_then_path_then_absolute_fallback() {
        let cancel = Cancel::new();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let resources = root.join("resource dir");
        let bin = root.join("path with spaces");
        let fallback = create(&root.join("custom path").join(BASENAME));
        let path = || [root.join("absent"), bin.clone()];
        let discover = |fallback: Option<&Path>| {
            discover_with_locations(&resources, path(), Vec::new, fallback, &cancel)
        };
        assert_eq!(discover(Some(&fallback)).unwrap(), fallback);
        let standard = create(&root.join("standard").join(BASENAME));
        assert_eq!(
            discover_with_locations(
                &resources,
                path(),
                || vec![standard.parent().unwrap().to_owned()],
                Some(&fallback),
                &cancel,
            )
            .unwrap(),
            standard
        );
        let system = create(&bin.join(BASENAME));
        assert_eq!(discover(Some(&fallback)).unwrap(), system);
        let bundled = create(&resources.join("decoders/ws").join(BASENAME));
        assert_eq!(discover(Some(&fallback)).unwrap(), bundled);
        fs::remove_file(&bundled).unwrap();
        fs::write(&bundled, b"not an executable").unwrap();
        assert_eq!(discover(Some(&fallback)).unwrap(), system);
        fs::remove_file(system).unwrap();
        assert!(discover(Some(Path::new(BASENAME))).is_err());
        let error = discover(None).unwrap_err();
        assert!(error.to_string().contains("jt9 not found"));
        cancel.cancel();
        assert!(discover(Some(&fallback)).unwrap_err().is::<Cancelled>());
    }
}
