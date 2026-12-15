use std::{env, fs, path::PathBuf};

pub fn executable(env_var: &str, name: &str) -> PathBuf {
    let filename = format!("{name}{}", env::consts::EXE_SUFFIX);
    let candidate = env::var_os(env_var)
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("PATH").and_then(|path| {
                env::split_paths(&path)
                    .map(|dir| dir.join(&filename))
                    .find(|p| p.is_file())
            })
        })
        .unwrap_or_else(|| panic!("install WSJT-X or set {env_var} to the {filename} executable"));
    fs::canonicalize(&candidate)
        .unwrap_or_else(|e| panic!("cannot resolve {}: {e}", candidate.display()))
}
