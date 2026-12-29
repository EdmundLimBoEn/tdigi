//! Passive DE-19 discovery. Never open a serial port to identify a pair.
use std::collections::BTreeSet;

#[derive(Debug, serde::Serialize, PartialEq)]
pub struct Pair {
    pub port: String,
    pub input: String,
    pub output: Option<String>,
}

#[derive(Default)]
struct Topology {
    // Group by non-root hub, then by physical device for duplex audio.
    serial: BTreeSet<(String, String)>,
    audio: BTreeSet<(String, String, String)>,
}

type Devices = [(String, String)];
#[cfg(test)]
mod tests;

fn unique<T>(mut choices: impl Iterator<Item = T>) -> Option<T> {
    let first = choices.next()?;
    choices.next().is_none().then_some(first)
}

impl Topology {
    fn pair(
        &self,
        inputs: &Devices,
        outputs: &Devices,
        matches: fn(&str, &str) -> bool,
    ) -> Option<Pair> {
        let mut choices = BTreeSet::new();
        for (hub, port) in &self.serial {
            if hub.is_empty() {
                continue;
            }
            for (parent, device, key) in &self.audio {
                if parent != hub {
                    continue;
                }
                for (id, _) in inputs {
                    if matches(id, key) {
                        choices.insert((port, parent, device, id));
                    }
                }
            }
        }
        let (port, hub, device, input) = unique(choices.into_iter())?;
        let playback = outputs
            .iter()
            .filter(|(id, _)| {
                self.audio
                    .iter()
                    .any(|(parent, card, key)| parent == hub && card == device && matches(id, key))
            })
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>();
        Some(Pair {
            port: port.clone(),
            input: input.clone(),
            output: unique(playback.into_iter()).cloned(),
        })
    }
}

/// Return a suggestion only when a single WCH serial port shares a local hub
/// with an identifiable input. Playback is a suggestion, never a TX enable.
pub fn detect(inputs: &Devices, outputs: &Devices) -> Option<Pair> {
    #[cfg(target_os = "linux")]
    {
        linux(
            std::path::Path::new("/sys/class"),
            &super::super::serial::ports().ok()?,
            inputs,
        )
        .pair(inputs, outputs, alsa)
    }
    #[cfg(target_os = "macos")]
    {
        let tree = std::process::Command::new("/usr/sbin/ioreg")
            .args(["-r", "-c", "IOUSBHostDevice", "-l", "-w0"])
            .output()
            .ok()?;
        mac(&String::from_utf8_lossy(&tree.stdout)).pair(inputs, outputs, coreaudio)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let listing = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("de19.ps1"),
            ])
            .creation_flags(0x08000000)
            .output()
            .ok()?;
        windows(&String::from_utf8_lossy(&listing.stdout)).pair(inputs, outputs, wasapi)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    None
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn linux(class: &std::path::Path, ports: &[String], inputs: &Devices) -> Topology {
    use std::{fs, path::Path};
    fn usb_device(path: &Path) -> Option<(String, String)> {
        let path = path.canonicalize().ok()?;
        let usb = path.ancestors().find(|p| p.join("idVendor").is_file())?;
        let hub = usb.parent()?;
        if !hub.join("idVendor").is_file() || hub.file_name()?.to_str()?.starts_with("usb") {
            return None;
        }
        Some((
            hub.to_str()?.into(),
            fs::read_to_string(usb.join("idVendor")).ok()?.trim().into(),
        ))
    }
    let mut tree = Topology::default();
    for port in ports {
        if let Some(name) = port.strip_prefix("/dev/")
            && let Some((hub, vendor)) = usb_device(&class.join("tty").join(name).join("device"))
            && vendor == "1a86"
        {
            tree.serial.insert((hub, port.clone()));
        }
    }
    if let Ok(cards) = fs::read_dir(class.join("sound")) {
        for card in cards.flatten() {
            if card.file_name().to_string_lossy().starts_with("card")
                && let Ok(id) = fs::read_to_string(card.path().join("id"))
                && let Some((hub, _)) = usb_device(&card.path().join("device"))
            {
                // CPAL may supply both named and numeric aliases for one PCM.
                let name = id.trim();
                let index = card.file_name().to_string_lossy()[4..].to_owned();
                let key = if inputs.iter().any(|(id, _)| alsa(id, name)) {
                    name.to_owned()
                } else {
                    index
                };
                tree.audio.insert((hub, name.to_owned(), key));
            }
        }
    }
    tree
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn alsa(id: &str, card: &str) -> bool {
    // Ignore plugin aliases of the same hardware.
    id.split_once(':')
        .is_some_and(|(_, pcm)| pcm == format!("hw:CARD={card},DEV=0"))
}

#[cfg(any(target_os = "macos", test))]
fn mac(tree: &str) -> Topology {
    let mut result = Topology::default();
    let mut stack = Vec::<(usize, u32, bool)>::new();
    for line in tree.lines() {
        if let Some(depth) = line.find("+-o ") {
            while stack.last().is_some_and(|(d, ..)| *d >= depth) {
                stack.pop();
            }
            if line.contains("<class IOUSBHostDevice,") {
                stack.push((depth, 0, false));
            }
            continue;
        }
        let Some((_, location, wch)) = stack.last_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if key.ends_with("\"locationID\"") && *location == 0 {
            *location = value.parse().unwrap_or_default();
        } else if key.ends_with("\"idVendor\"") {
            *wch = value == "6790";
        }
        // The low six nibbles encode successive USB ports. Exclude root hubs.
        let path = format!("{:08x}", *location);
        let path = path.trim_end_matches('0');
        if path.len() < 4 {
            continue;
        }
        let hub = path[..path.len() - 1].to_owned();
        if *wch && key.ends_with("\"IOCalloutDevice\"") && value.starts_with("/dev/cu.") {
            result.serial.insert((hub, value.into()));
        } else if key.ends_with("\"bInterfaceClass\"") && value == "1" {
            let key = format!("{:x}", *location);
            result.audio.insert((hub, key.clone(), key));
        }
    }
    result
}

#[cfg(any(target_os = "macos", test))]
fn coreaudio(id: &str, location: &str) -> bool {
    id.contains("AppleUSBAudioEngine:")
        && id.split(':').any(|part| {
            part.trim_start_matches("0x")
                .trim_start_matches('0')
                .eq_ignore_ascii_case(location)
        })
}

#[cfg(any(windows, test))]
fn windows(listing: &str) -> Topology {
    let mut tree = Topology::default();
    for line in listing.lines() {
        let Some((hub, id)) = line.split_once('|') else {
            continue;
        };
        if id.starts_with("COM") {
            tree.serial.insert((hub.into(), id.into()));
        } else if let Some((device, endpoint)) = id.split_once('|')
            && endpoint.starts_with('{')
        {
            tree.audio
                .insert((hub.into(), device.into(), endpoint.into()));
        }
    }
    tree
}

#[cfg(any(windows, test))]
fn wasapi(id: &str, endpoint: &str) -> bool {
    id.split_once(':')
        .is_some_and(|(_, value)| value.eq_ignore_ascii_case(endpoint))
}
