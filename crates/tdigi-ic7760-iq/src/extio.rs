//! Winrad ExtIO callback host, restricted to the Icom RF deck plugin.
use super::*;
use libloading::{
    Library,
    os::windows::{self, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32},
};
use std::{
    ffi::c_void,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
};

const DLL: &str = "ExtIO_IC7760.dll";
type Callback = unsafe extern "C" fn(i32, i32, f32, *const c_void) -> i32;
type Action = unsafe extern "system" fn();
type Query = unsafe extern "system" fn() -> i32;
type Set = unsafe extern "system" fn(i32) -> i32;
type SetCallback = unsafe extern "system" fn(Option<Callback>);
type Rates = unsafe extern "system" fn(i32, *mut f64) -> i32;
type Init = unsafe extern "system" fn(*mut u8, *mut u8, *mut i32) -> u8;
type Open = unsafe extern "system" fn() -> u8;

// ExtIO has no user-data pointer. Hold one exclusive slot until CloseHW.
static SINK: Mutex<Option<SyncSender<Vec<u8>>>> = Mutex::new(None);
static FAILED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn callback(count: i32, status: i32, _offset: f32, data: *const c_void) -> i32 {
    if count <= 0 {
        if count < 0 && matches!(status, 0 | 3 | 108 | 126 | 128..=130 | 146 | 147) {
            FAILED.store(true, Ordering::Release);
        }
        return 0;
    }
    if data.is_null() || count > 1_048_576 || FAILED.load(Ordering::Acquire) {
        FAILED.store(true, Ordering::Release);
        return 0;
    }
    if let Ok(slot) = SINK.lock()
        && let Some(tx) = slot.as_ref()
    {
        // InitHW type 3 guarantees count interleaved little-endian i16 pairs
        // valid only for this callback. Never block the vendor thread on DSP.
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), count as usize * 4) };
        if tx.try_send(bytes.to_vec()).is_err() {
            FAILED.store(true, Ordering::Release);
        }
    }
    0
}

fn locate(out: &mut dyn Write) -> Result<PathBuf> {
    let paths = if let Some(path) = std::env::var_os("TDIGI_EXTIO_DLL") {
        let path = PathBuf::from(path);
        if !path.is_absolute()
            || !path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(DLL))
        {
            return Err("TDIGI_EXTIO_DLL must be the absolute path to ExtIO_IC7760.dll".into());
        }
        vec![path]
    } else {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(std::env::var_os)
            .flat_map(|dir| {
                ["HDSDR", r"Icom\HDSDR"].map(|folder| PathBuf::from(&dir).join(folder).join(DLL))
            })
            .collect()
    };
    let mut x86 = false;
    for path in paths {
        if !path.is_file() {
            writeln!(out, "ExtIO not found: {}", path.display())?;
            continue;
        }
        let arch = pe::machine(std::fs::File::open(&path)?)?;
        writeln!(out, "ExtIO found: {} ({arch})", path.display())?;
        if arch == "x64" && cfg!(target_arch = "x86_64") {
            return Ok(path);
        }
        x86 |= arch == "32-bit x86";
    }
    if x86 {
        return Err(
            "only 32-bit ExtIO found. x64 TDIGI cannot load it. InitHW/OpenHW skipped".into(),
        );
    }
    Err("no compatible x64 ExtIO_IC7760.dll found. Set TDIGI_EXTIO_DLL or install https://www.icomjapan.com/support/firmware_driver/4190/".into())
}

struct Host {
    queue: Receiver<Vec<u8>>,
    get_lo: Query,
    get_rate: Query,
    restore: Option<(Set, i32)>,
    callback: SetCallback,
    stop: Action,
    close: Action,
    started: bool,
    opened: bool,
    lib: Library,
}

pub(super) fn open(out: &mut dyn Write) -> Result<Box<dyn Stream>> {
    let path = locate(out)?;
    let (tx, queue) = mpsc::sync_channel(16);
    // Resolve the Winrad ABI before initialization. Keep the module loaded
    // until its producer has stopped and no callback references remain.
    unsafe {
        let lib: Library = windows::Library::load_with_flags(
            &path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )?
        .into();
        let init = *lib.get::<Init>(b"InitHW")?;
        let open = *lib.get::<Open>(b"OpenHW")?;
        let start = *lib.get::<Set>(b"StartHW")?;
        let set_callback = *lib.get::<SetCallback>(b"SetCallback")?;
        let get_lo = *lib.get::<Query>(b"GetHWLO")?;
        let get_rate = *lib.get::<Query>(b"GetHWSR")?;
        let stop = *lib.get::<Action>(b"StopHW")?;
        let close = *lib.get::<Action>(b"CloseHW")?;
        // Check the tuning ABI but never request a new LO on this RX-only path.
        lib.get::<Set>(b"SetHWLO")?;
        let mut slot = SINK.lock().map_err(|_| "ExtIO callback unavailable")?;
        if slot.is_some() {
            return Err("ExtIO already in use".into());
        }
        FAILED.store(false, Ordering::Release);
        *slot = Some(tx);
        drop(slot);
        let mut host = Host {
            queue,
            get_lo,
            get_rate,
            restore: None,
            callback: set_callback,
            stop,
            close,
            started: false,
            opened: false,
            lib,
        };
        let mut name = [0; 256];
        let mut model = [0; 256];
        let mut kind = 0;
        if init(name.as_mut_ptr(), model.as_mut_ptr(), &mut kind) == 0 {
            return Err("InitHW failed, OpenHW skipped".into());
        }
        writeln!(out, "ExtIO InitHW OK (type {kind})")?;
        if kind != 3 {
            return Err("ExtIO requires 16-bit PCM I/Q (type 3). OpenHW skipped".into());
        }
        set_callback(Some(callback));
        if open() == 0 {
            set_callback(None);
            return Err("OpenHW failed".into());
        }
        host.opened = true;
        writeln!(
            out,
            "ExtIO OpenHW OK. Select MAIN and Only HDSDR sync in Icom I/Q settings."
        )?;
        host.configure_rate()?;
        let lo = host.frequency()?;
        let count = start(lo as i32);
        if count <= 0 {
            return Err(format!("ExtIO StartHW({lo}) returned {count}").into());
        }
        host.started = true;
        writeln!(out, "ExtIO StartHW at {lo} Hz, {count} pairs/block")?;
        if get_rate() != RATE as i32 {
            return Err("ExtIO sample rate mismatch".into());
        }
        Ok(Box::new(host))
    }
}

impl Host {
    fn configure_rate(&mut self) -> Result<()> {
        unsafe {
            if (self.get_rate)() == RATE as i32 {
                return Ok(());
            }
            let rates = self.lib.get::<Rates>(b"ExtIoGetSrates")?;
            let index = self.lib.get::<Query>(b"ExtIoGetActualSrateIdx")?();
            let set = *self.lib.get::<Set>(b"ExtIoSetSrate")?;
            if index < 0 {
                return Err("cannot preserve ExtIO sample rate".into());
            }
            for i in 0..128 {
                let mut hz = 0.;
                if rates(i, &mut hz) != 0 {
                    break;
                }
                if hz == f64::from(RATE) {
                    self.restore = Some((set, index));
                    if set(i) == 0 {
                        return Ok(());
                    }
                    return Err("ExtIoSetSrate failed".into());
                }
            }
            Err("ExtIO does not offer 1920000 samples/s".into())
        }
    }
}

impl Stream for Host {
    fn backend(&self) -> &'static str {
        "ExtIO I/Q"
    }
    fn frequency(&mut self) -> Result<i64> {
        let lo = unsafe { (self.get_lo)() };
        if !(30_000..=60_000_000).contains(&lo) {
            return Err(format!("invalid ExtIO GetHWLO: {lo}").into());
        }
        Ok(lo.into())
    }
    fn read(&mut self) -> Result<Vec<Complex32>> {
        let block = self
            .queue
            .recv_timeout(Duration::from_millis(TIMEOUT_MS.into()))
            .map_err(|e| format!("ExtIO callback: {e}"))?;
        if FAILED.load(Ordering::Acquire) || unsafe { (self.get_rate)() } != RATE as i32 {
            return Err("ExtIO stopped, overflowed or changed sample format/rate".into());
        }
        samples(&block)
    }
    fn discard_pending(&mut self) -> u64 {
        self.queue.try_iter().map(|b| (b.len() / 4) as u64).sum()
    }
    fn stop(&mut self) -> Result<()> {
        unsafe {
            if std::mem::take(&mut self.started) {
                (self.stop)();
            }
            let failed = self
                .restore
                .take()
                .is_some_and(|(set, index)| set(index) != 0);
            if std::mem::take(&mut self.opened) {
                (self.callback)(None);
                (self.close)();
            }
            if failed {
                return Err("could not restore ExtIO sample rate".into());
            }
        }
        Ok(())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.stop();
        if let Ok(mut slot) = SINK.lock() {
            *slot = None;
        }
    }
}

#[test]
fn callback_copies_pairs_and_rejects_overflow_or_disconnect() {
    let (tx, rx) = mpsc::sync_channel(1);
    *SINK.lock().unwrap() = Some(tx);
    FAILED.store(false, Ordering::Release);
    let mut bytes = [0_u8, 0x40, 0, 0x80];
    unsafe {
        callback(-1, 1, 0., std::ptr::null());
        callback(1, 0, 0., bytes.as_ptr().cast());
        bytes.fill(0);
        assert!(!FAILED.load(Ordering::Acquire));
        callback(1, 0, 0., bytes.as_ptr().cast());
        assert!(FAILED.swap(false, Ordering::AcqRel));
        assert_eq!(
            samples(&rx.recv().unwrap()).unwrap(),
            [Complex32::new(0.5, -1.)]
        );
        callback(-1, 0, 0., std::ptr::null());
        assert!(FAILED.swap(false, Ordering::AcqRel));
    }
    *SINK.lock().unwrap() = None;
}
