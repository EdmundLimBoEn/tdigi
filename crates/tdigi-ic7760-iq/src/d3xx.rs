use super::*;
use libloading::Library;
use std::{
    ffi::{CString, c_ulong, c_void},
    path::PathBuf,
};

#[cfg(windows)]
const INSTALL: &str = "Install Icom's IC-7760 USB I/Q Package for HDSDR (setup64) https://www.icomjapan.com/support/firmware_driver/4190/ and the x64 FTDI D3XX runtime https://ftdichip.com/drivers/d3xx-drivers/";
#[cfg(target_os = "macos")]
const INSTALL: &str = "Install the matching macOS FTDI D3XX libftd3xx.dylib from https://ftdichip.com/drivers/d3xx-drivers/";

type Handle = *mut c_void;
type Create = unsafe extern "system" fn(*const u8, c_ulong, *mut Handle) -> u32;
type Close = unsafe extern "system" fn(Handle) -> u32;
#[cfg(windows)]
type Last = *mut c_void;
#[cfg(target_os = "macos")]
type Last = c_ulong;
type Pipe = unsafe extern "system" fn(Handle, u8, *mut u8, c_ulong, *mut c_ulong, Last) -> u32;

struct Driver {
    handle: Handle,
    read: Pipe,
    write: Pipe,
    close: Close,
    _library: Library,
}

// The receiver exclusively owns this synchronous handle, including during Drop.
unsafe impl Send for Driver {}

fn paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    let defaults =
        [
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
                .join(r"System32\FTD3XX.dll"),
        ];
    #[cfg(target_os = "macos")]
    let defaults = [
        PathBuf::from("/usr/local/lib/libftd3xx.dylib"),
        PathBuf::from("/opt/homebrew/lib/libftd3xx.dylib"),
    ];
    match std::env::var_os("TDIGI_D3XX_LIBRARY") {
        Some(path) => vec![PathBuf::from(path)],
        None => defaults.to_vec(),
    }
}

#[cfg(windows)]
pub(super) fn report(out: &mut dyn Write) -> Result<()> {
    for path in paths() {
        if path.is_file() {
            writeln!(out, "FTD3XX.dll found: {}", path.display())?;
        } else {
            writeln!(out, "FTD3XX.dll not found at {}. {INSTALL}", path.display())?;
        }
    }
    Ok(())
}

fn load(out: &mut dyn Write) -> Result<Library> {
    let mut failures = vec![];
    for path in paths() {
        if !path.is_absolute() {
            return Err("TDIGI_D3XX_LIBRARY must be an absolute path".into());
        }
        // Load only from the system location or an explicit operator path.
        match unsafe { Library::new(&path) } {
            Ok(lib) => {
                writeln!(out, "D3XX found and loaded: {}", path.display())?;
                return Ok(lib);
            }
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("D3XX not found or failed to load ({}). {INSTALL}. Set TDIGI_D3XX_LIBRARY to the absolute library path if installed elsewhere.",failures.join(", ")).into())
}

fn check(op: &str, status: u32) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("{op} failed with FT_STATUS {status}. {INSTALL}").into())
    }
}

pub(super) fn open(out: &mut dyn Write) -> Result<Box<dyn Transport>> {
    let lib = load(out)?;
    let desc = CString::new(PRODUCT)?;
    let mut handle = std::ptr::null_mut();
    // All symbols come from the same library, retained until after FT_Close.
    unsafe {
        let list =
            lib.get::<unsafe extern "system" fn(*mut c_ulong) -> u32>(b"FT_CreateDeviceInfoList")?;
        let mut count = 0;
        check("FT_CreateDeviceInfoList", list(&mut count))?;
        writeln!(out, "D3XX enumerated {count} device(s)")?;
        let create = lib.get::<Create>(b"FT_Create")?;
        let close = *lib.get::<Close>(b"FT_Close")?;
        let read = *lib.get::<Pipe>(b"FT_ReadPipe")?;
        let write = *lib.get::<Pipe>(b"FT_WritePipe")?;
        #[cfg(windows)]
        let timeout =
            *lib.get::<unsafe extern "system" fn(Handle, u8, u32) -> u32>(b"FT_SetPipeTimeout")?;
        check(
            "FT_Create by IC-7760 description",
            create(desc.as_ptr().cast(), 2, &mut handle),
        )?;
        if handle.is_null() {
            return Err("FT_Create returned an empty handle".into());
        }
        let driver = Driver {
            handle,
            read,
            write,
            close,
            _library: lib,
        };
        #[cfg(windows)]
        for endpoint in [IQ, ACK, CMD] {
            check("FT_SetPipeTimeout", timeout(handle, endpoint, TIMEOUT_MS))?;
        }
        writeln!(out, "FT_Create opened {PRODUCT}")?;
        Ok(Box::new(driver))
    }
}

impl Driver {
    fn transfer(&mut self, endpoint: u8, bytes: &mut [u8]) -> Result<usize> {
        let (op, pipe) = if endpoint == CMD {
            ("FT_WritePipe", self.write)
        } else {
            ("FT_ReadPipe", self.read)
        };
        let mut count = 0;
        #[cfg(windows)]
        let last = std::ptr::null_mut();
        #[cfg(target_os = "macos")]
        let last = TIMEOUT_MS.into();
        // Windows uses a null OVERLAPPED, macOS takes a timeout in milliseconds.
        check(op, unsafe {
            pipe(
                self.handle,
                endpoint,
                bytes.as_mut_ptr(),
                bytes.len() as c_ulong,
                &mut count,
                last,
            )
        })?;
        Ok(count as usize)
    }
}

impl Transport for Driver {
    fn write(&mut self, frame: &[u8]) -> Result<()> {
        let n = self.transfer(CMD, &mut frame.to_vec())?;
        if n != frame.len() {
            return Err(format!("short write {n}/{}", frame.len()).into());
        }
        Ok(())
    }
    fn read(&mut self, endpoint: u8, length: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![0; length];
        let n = self.transfer(endpoint, &mut bytes)?;
        if n > length {
            return Err("D3XX returned excessive byte count".into());
        }
        bytes.truncate(n);
        Ok(bytes)
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.handle);
        }
    }
}
