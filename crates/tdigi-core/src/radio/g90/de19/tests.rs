use super::*;

fn devices(ids: &[&str]) -> Vec<(String, String)> {
    ids.iter()
        .map(|id| (id.to_string(), "USB Audio Device".into()))
        .collect()
}

#[cfg(unix)]
#[test]
fn linux_maps_sysfs_siblings_to_exact_card_and_skips_alsa_aliases() {
    use std::{fs, os::unix::fs::symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (name, vendor) in [
        ("1-2", "1234"),
        ("1-2/1-2.1", "1a86"),
        ("1-2/1-2.2", "0d8c"),
        ("1-3", "1a86"),
    ] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("idVendor"), vendor).unwrap();
    }
    for (class, dev) in [
        ("tty/ttyUSB0", "1-3"),
        ("tty/ttyUSB1", "1-2/1-2.1"),
        ("sound/card2", "1-2/1-2.2"),
    ] {
        fs::create_dir_all(root.join(class)).unwrap();
        symlink(root.join(dev), root.join(class).join("device")).unwrap();
    }
    fs::write(root.join("sound/card2/id"), "Device\n").unwrap();
    let ports = ["/dev/ttyUSB0".into(), "/dev/ttyUSB1".into()];
    let inputs = devices(&[
        "alsa:hw:CARD=Device2,DEV=0",
        "alsa:plughw:CARD=Device,DEV=0",
        "alsa:hw:CARD=Device,DEV=0",
    ]);
    let pair = linux(root, &ports, &inputs)
        .pair(&inputs, &inputs, alsa)
        .unwrap();
    assert_eq!(pair.port, "/dev/ttyUSB1");
    assert_eq!(pair.input, inputs[2].0);
    assert_eq!(pair.output, Some(pair.input));
    let numeric = devices(&["alsa:hw:CARD=2,DEV=0"]);
    assert_eq!(
        linux(root, &ports, &numeric)
            .pair(&numeric, &[], alsa)
            .unwrap()
            .input,
        numeric[0].0
    );
    fs::write(root.join("1-2/1-2.1/idVendor"), "0403").unwrap();
    assert!(
        linux(root, &ports, &inputs)
            .pair(&inputs, &[], alsa)
            .is_none()
    );
}

#[test]
fn apple_uses_usb_location_in_coreaudio_uid_and_callout_path() {
    let tree = mac(&format!(
        r#"
+-o USB Serial  <class IOUSBHostDevice, id 1>
  | "locationID" = {}
  | "idVendor" = 6790
  +-o driver <class IOSerialBSDClient, id 2>
        "IOCalloutDevice" = "/dev/cu.usbserial-1"
+-o USB Audio <class IOUSBHostDevice, id 3>
  | "locationID" = {}
  +-o Audio <class IOUSBHostInterface, id 4>
        "bInterfaceClass" = 1
"#,
        0x14210000, 0x14220000
    ));
    let inputs = devices(&[
        "coreaudio:AppleUSBAudioEngine:Generic:Device:14320000:1",
        "coreaudio:AppleUSBAudioEngine:Generic:Device:14220000:1",
    ]);
    assert!(tree.pair(&inputs[..1], &[], coreaudio).is_none());
    let pair = tree.pair(&inputs, &[], coreaudio).unwrap();
    assert_eq!(pair.input, inputs[1].0);
    assert_eq!(pair.port, "/dev/cu.usbserial-1");
}

#[test]
fn windows_matches_endpoint_ids_not_labels_and_refuses_ambiguous_hubs() {
    let listing = "hub1|COM7\r\nhub1|codec|{IN}\r\nhub1|codec|{OUT}\r\nhub2|other|{OTHER}";
    let inputs = devices(&["wasapi:{other}", "wasapi:{in}"]);
    let outputs = devices(&["wasapi:{out}"]);
    let pair = windows(listing).pair(&inputs, &outputs, wasapi).unwrap();
    assert_eq!(
        (pair.port, pair.input, pair.output),
        (
            "COM7".into(),
            inputs[1].0.clone(),
            Some(outputs[0].0.clone())
        )
    );
    let different = listing.replace("codec|{OUT}", "speaker|{OUT}");
    assert!(
        windows(&different)
            .pair(&inputs, &outputs, wasapi)
            .unwrap()
            .output
            .is_none()
    );
    for extra in ["hub2|COM8", "hub1|COM9", "hub1|other|{OTHER}"] {
        assert!(
            windows(&format!("{listing}\n{extra}"))
                .pair(&inputs, &outputs, wasapi)
                .is_none()
        );
    }
    assert!(
        windows("hub2|COM8\nhub1|codec|{IN}")
            .pair(&inputs, &[], wasapi)
            .is_none()
    );
}
