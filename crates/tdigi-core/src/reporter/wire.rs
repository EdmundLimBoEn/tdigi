//! PSK Reporter profile from WS 3.2.0 Network/PSKReporterIPFIX.cpp:9-32,52-70,
//! 73-153,167-218,234-289. See https://pskreporter.info/pskdev.html.
use super::{Receiver, Spot, normalize_grid, valid_call};

pub(super) const BUDGET: usize = 952;
const PEN: u32 = 30351;
const SENDER: u16 = 0x50e3;
const RECEIVER: u16 = 0x50e2;
const VAR: u16 = 0xffff;

fn u16_be(buf: &mut Vec<u8>, value: u16) {
    buf.extend(value.to_be_bytes());
}
fn u32_be(buf: &mut Vec<u8>, value: u32) {
    buf.extend(value.to_be_bytes());
}

fn set(buf: &mut Vec<u8>, id: u16, write: impl FnOnce(&mut Vec<u8>)) {
    let start = buf.len();
    u16_be(buf, id);
    u16_be(buf, 0);
    write(buf);
    while !(buf.len() - start).is_multiple_of(4) {
        buf.push(0);
    }
    let len = (buf.len() - start) as u16;
    buf[start + 2..start + 4].copy_from_slice(&len.to_be_bytes());
}

fn enterprise(buf: &mut Vec<u8>, ie: u16, len: u16) {
    u16_be(buf, 0x8000 | ie);
    u16_be(buf, len);
    u32_be(buf, PEN);
}

fn templates(buf: &mut Vec<u8>) {
    set(buf, 2, |buf| {
        u16_be(buf, SENDER);
        u16_be(buf, 7);
        for (ie, len) in [(1, VAR), (5, 5), (6, 1), (10, VAR), (3, VAR), (11, 1)] {
            enterprise(buf, ie, len);
        }
        u16_be(buf, 150);
        u16_be(buf, 4);
    });
    set(buf, 3, |buf| {
        u16_be(buf, RECEIVER);
        u16_be(buf, 5);
        u16_be(buf, 1);
        for ie in [2, 4, 8, 9, 13] {
            enterprise(buf, ie, VAR);
        }
    });
}

fn string(buf: &mut Vec<u8>, value: &str) {
    debug_assert!(value.len() <= 254);
    buf.push(value.len() as u8);
    buf.extend(value.as_bytes());
}

fn sender_bytes(buf: &mut Vec<u8>, spot: &Spot) {
    string(buf, &spot.call);
    buf.extend(&spot.frequency_hz.to_be_bytes()[3..]);
    buf.push(spot.snr_db as u8);
    string(buf, &spot.mode.to_string());
    string(buf, &spot.grid);
    buf.push(1); // automatic report, not a logged QSO
    u32_be(buf, spot.utc);
}

pub(super) fn valid_spot(spot: &Spot) -> bool {
    valid_call(&spot.call)
        && spot.call == spot.call.trim().to_ascii_uppercase()
        && (spot.grid.is_empty()
            || normalize_grid(&spot.grid).as_deref() == Some(spot.grid.as_str()))
        && (1..1u64 << 40).contains(&spot.frequency_hz)
        && matches!(
            spot.mode,
            crate::decoder::Mode::Ft8 | crate::decoder::Mode::Ft4
        )
}

pub(super) fn encode<'a>(
    receiver: &Receiver,
    spots: impl IntoIterator<Item = &'a Spot>,
    export_utc: u32,
    sequence: u32,
    domain: u32,
    include_templates: bool,
) -> crate::Result<(Vec<u8>, usize)> {
    if !receiver.valid() {
        return Err("invalid receiver metadata".into());
    }
    let mut buf = Vec::with_capacity(BUDGET);
    u16_be(&mut buf, 10);
    u16_be(&mut buf, 0);
    u32_be(&mut buf, export_utc);
    u32_be(&mut buf, sequence);
    u32_be(&mut buf, domain);
    if include_templates {
        templates(&mut buf);
    }
    set(&mut buf, RECEIVER, |buf| {
        string(buf, &receiver.call);
        string(buf, &receiver.grid);
        string(buf, concat!("TDIGI ", env!("CARGO_PKG_VERSION")));
        string(buf, &receiver.antenna);
        string(buf, "");
    });
    let mut records = Vec::new();
    let mut consumed = 0;
    for spot in spots {
        if !valid_spot(spot) {
            return Err("invalid sender metadata".into());
        }
        let len = records.len();
        sender_bytes(&mut records, spot);
        if buf.len() + (4 + records.len()).next_multiple_of(4) > BUDGET {
            records.truncate(len);
            break;
        }
        consumed += 1;
    }
    if consumed == 0 {
        return Err("no sender record fits packet".into());
    }
    set(&mut buf, SENDER, |buf| buf.extend(records));
    let len = buf.len() as u16;
    buf[2..4].copy_from_slice(&len.to_be_bytes());
    Ok((buf, consumed))
}
