use super::Result;
use std::io::{Read, Seek, SeekFrom};

// setup64 selects the OS driver, not necessarily an x64 ExtIO plugin.
pub(super) fn machine(mut file: impl Read + Seek) -> Result<&'static str> {
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err("missing DOS header".into());
    }
    let offset = u32::from_le_bytes(dos[60..].try_into()?);
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut header = [0; 6];
    file.read_exact(&mut header)?;
    if &header[..4] != b"PE\0\0" {
        return Err("missing PE signature".into());
    }
    Ok(match u16::from_le_bytes([header[4], header[5]]) {
        0x8664 => "x64",
        0x014c => "32-bit x86",
        0xaa64 => "ARM64",
        _ => "unknown architecture",
    })
}

#[test]
fn detects_plugin_architecture_before_load() {
    use std::io::Cursor;
    let mut dll = [0; 70];
    dll[..2].copy_from_slice(b"MZ");
    dll[60] = 64;
    dll[64..66].copy_from_slice(b"PE");
    dll[68..].copy_from_slice(&[0x4c, 1]);
    assert_eq!(machine(Cursor::new(dll)).unwrap(), "32-bit x86");
    dll[68..].copy_from_slice(&[0x64, 0x86]);
    assert_eq!(machine(Cursor::new(dll)).unwrap(), "x64");
    dll[60] = 255;
    assert!(machine(Cursor::new(dll)).is_err());
}
