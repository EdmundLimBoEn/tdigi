//! Candidate names only. Opening a serial port can change the radio's control lines.
use crate::Result;

/// Suggest local serial ports without probing the radio or changing its settings.
pub fn ports() -> Result<Vec<String>> {
    #[cfg(windows)]
    {
        let devices = serialport::available_ports()?;
        Ok(com_ports(devices.into_iter().map(|port| port.port_name)))
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        // The Linux libudev backend can open serial8250 ports while enumerating.
        device_paths(std::path::Path::new("/dev"), cfg!(target_os = "macos"))
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    Ok(Vec::new())
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn device_paths(dir: &std::path::Path, macos: bool) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file = entry.file_name();
        let Some(name) = file.to_str() else { continue };
        let candidate = if macos {
            name.starts_with("cu.") && name.len() > 3 && !name.chars().any(char::is_control)
        } else {
            name.strip_prefix("ttyACM")
                .or_else(|| name.strip_prefix("ttyUSB"))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        };
        if candidate && let Some(path) = entry.path().to_str() {
            paths.push(path.to_owned());
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

#[cfg(any(windows, test))]
fn com_ports(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut ports: Vec<_> = names
        .filter_map(|name| {
            let upper = name.to_ascii_uppercase();
            let number = upper.strip_prefix("COM")?;
            if number.starts_with('0') || !number.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            number.parse::<u32>().ok()
        })
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports.into_iter().map(|n| format!("COM{n}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_device_names_stay_on_their_platform_and_leave_other_ttys_out() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "ttyUSB3",
            "cu.usbserial-1",
            "ttyACM0",
            "tty0",
            "ttyUSB",
            "ttyUSB2.lock",
            "ttyACM-1",
            "ttyACM２",
            "tty.usbserial-1",
            "cu.Bluetooth-Incoming-Port",
        ] {
            std::fs::File::create(root.join(name)).unwrap();
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            for name in [b"cu.a\ncu.b".as_slice(), b"cu.bad\xff", b"ttyUSB9\xff"] {
                std::fs::File::create(root.join(std::ffi::OsStr::from_bytes(name))).unwrap();
            }
        }

        let expected = |name: &str| root.join(name).to_str().unwrap().to_owned();
        assert_eq!(
            device_paths(root, false).unwrap(),
            [expected("ttyACM0"), expected("ttyUSB3")]
        );
        assert_eq!(
            device_paths(root, true).unwrap(),
            [
                expected("cu.Bluetooth-Incoming-Port"),
                expected("cu.usbserial-1")
            ]
        );
        assert!(device_paths(&root.join("missing"), false).is_err());
    }

    #[test]
    fn windows_suggestions_are_unique_serial_ports_in_numeric_order() {
        let names = [
            "COM10", "LPT1", "", "COM", "com2", "COM2", "COM+9", "COM09", "COM3\0", "COM８",
        ];
        assert_eq!(
            com_ports(names.into_iter().map(String::from)),
            ["COM2", "COM10"]
        );
    }
}
