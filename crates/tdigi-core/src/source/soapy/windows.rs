use std::path::{Path, PathBuf};

// SoapySDR derives lib/SoapySDR/modules0.8 from the parent of its bin directory.
// Prefer an installed driver stack over the bare runtime shipped with TDIGI.
fn resolve_dll(
    app: &Path,
    root: Option<PathBuf>,
    path: impl Iterator<Item = PathBuf>,
) -> Option<PathBuf> {
    let bundle = app.join("soapy/bin/SoapySDR.dll");
    let installed = path
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("SoapySDR.dll"))
        .filter(|dll| dll.is_file());
    let mut fallback = None;
    if let Some(root) = root.filter(|dir| dir.is_absolute()) {
        let dll = root.join("bin/SoapySDR.dll");
        if dll.is_file() {
            return Some(dll);
        }
    }
    for dll in std::iter::once(bundle)
        .filter(|dll| dll.is_file())
        .chain(installed)
    {
        if dll
            .parent()?
            .parent()?
            .join("lib/SoapySDR/modules0.8")
            .is_dir()
        {
            return Some(dll);
        }
        fallback.get_or_insert(dll);
    }
    fallback
}

#[cfg(all(windows, target_env = "msvc"))]
pub(super) fn available() -> bool {
    use std::{env, ffi::CStr, os::windows::ffi::OsStrExt, sync::OnceLock};
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };

    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let Ok(exe) = env::current_exe() else {
            return false;
        };
        let Some(dll) = resolve_dll(
            exe.parent().unwrap(),
            env::var_os("SOAPY_SDR_ROOT").map(PathBuf::from),
            env::split_paths(&env::var_os("PATH").unwrap_or_default()),
        ) else {
            return false;
        };
        let wide: Vec<_> = dll.as_os_str().encode_wide().chain([0]).collect();
        // Keep this module loaded for the process lifetime. MSVC's delay loader
        // reuses the loaded DLL by name on the first Rust binding call.
        unsafe {
            let handle = LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if handle.is_null() {
                return false;
            }
            let Some(version) = GetProcAddress(handle, c"SoapySDR_getABIVersion".as_ptr().cast())
            else {
                return false;
            };
            // The C API returns a static, NUL-terminated ABI string.
            let version: unsafe extern "C" fn() -> *const std::ffi::c_char =
                std::mem::transmute(version);
            let abi = version();
            !abi.is_null() && CStr::from_ptr(abi) == c"0.8"
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn runtime(root: &Path) -> PathBuf {
        let dll = root.join("bin/SoapySDR.dll");
        fs::create_dir_all(dll.parent().unwrap()).unwrap();
        fs::write(&dll, []).unwrap();
        dll
    }

    #[test]
    fn bare_bundle_wins_over_bare_path_but_explicit_root_wins_over_both() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path();
        let root = app.join("Program Files/SDR");
        let installed = runtime(&root);
        let path = || std::iter::once(root.join("bin"));
        assert_eq!(resolve_dll(app, None, path()), Some(installed.clone()));
        let bundle = runtime(&app.join("soapy"));
        assert_eq!(resolve_dll(app, None, path()), Some(bundle));
        assert_eq!(
            resolve_dll(app, Some(root.clone()), path()),
            Some(installed)
        );
    }

    #[test]
    fn only_matching_module_tree_changes_runtime_preference() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path();
        let root = app.join("installed");
        let installed = runtime(&root);
        let bundle = runtime(&app.join("soapy"));
        let resolve = || resolve_dll(app, None, std::iter::once(root.join("bin")));
        fs::create_dir_all(root.join("lib/SoapySDR/modules0.9")).unwrap();
        assert_eq!(resolve(), Some(bundle.clone()));
        fs::create_dir_all(root.join("lib/SoapySDR/modules0.8")).unwrap();
        assert_eq!(resolve(), Some(installed));
        fs::create_dir_all(app.join("soapy/lib/SoapySDR/modules0.8")).unwrap();
        assert_eq!(resolve(), Some(bundle));
    }

    #[test]
    fn modules_and_directories_are_not_a_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("bin/SoapySDR.dll")).unwrap();
        fs::create_dir_all(root.join("lib/SoapySDR/modules0.8")).unwrap();
        assert_eq!(
            resolve_dll(
                root,
                Some(root.into()),
                [root.join("bin"), ".".into()].into_iter()
            ),
            None
        );
    }
}
