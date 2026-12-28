use std::{
    fs::{File, Metadata, OpenOptions},
    io::{self, Read},
    path::Path,
};

/// Open and check a regular file, returning metadata from the same handle.
pub fn open(path: &Path, description: &str) -> io::Result<(File, Metadata)> {
    let not_regular = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a regular {description}: {}", path.display()),
        )
    };
    if !path.metadata()?.is_file() {
        return Err(not_regular());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A FIFO swapped in after the path check would otherwise wait for a writer.
        options.custom_flags(libc::O_NONBLOCK);
    }
    // A reader that omits FILE_SHARE_DELETE makes MoveFileEx(REPLACE_EXISTING)
    // fail with ERROR_ACCESS_DENIED. Share delete so a load cannot block a save.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_WRITE: u32 = 2;
        const FILE_SHARE_DELETE: u32 = 4;
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(not_regular());
    }
    Ok((file, metadata))
}

/// Open a regular file for readers that apply their own byte limit.
pub fn reader(path: &Path) -> io::Result<impl Read> {
    Ok(open(path, "file")?.0)
}

/// Read a regular file, following symlinks and rejecting special files.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}
