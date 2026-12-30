use super::{Key, Table};
use crate::{Cancel, Decode, decoder::Mode, reporter::parse_message};
use esftx::{Config, NarrowReceiver, Osd, Payload, SampleRate};

// Offsets count from the first on-air bit, following packjt77.unpack77.
// A 28-bit callsign field can itself contain a 22-bit hash.
fn fields(bits: u128) -> Vec<(usize, Key)> {
    let get = |start: u32, width: u32| ((bits >> (77 - start - width)) & ((1 << width) - 1)) as u32;
    let mut hashes = Vec::new();
    let mut call = |word, start| {
        if let Some(id) = get(start, 28)
            .checked_sub(2_063_592)
            .filter(|id| *id < 1 << 22)
        {
            hashes.push((word, Key::H22(id)));
        }
    };
    match get(74, 3) {
        0 => match get(71, 3) {
            1 => {
                call(0, 0);
                call(2, 28);
                hashes.push((3, Key::H10(get(56, 10) as u16)));
            }
            3 | 4 => {
                call(0, 0);
                call(1, 28);
            }
            6 if get(47, 3) == 2 => hashes.push((0, Key::H22(get(0, 22)))),
            6 => call(0, 0),
            _ => {}
        },
        1 | 2 => {
            call(0, 0);
            let modified_cq = (3..2_063_592).contains(&get(0, 28));
            call(1 + usize::from(modified_cq), 29);
        }
        3 => {
            let tu = get(0, 1) as usize;
            call(tu, 1);
            call(tu + 1, 29);
        }
        4 if get(73, 1) == 0 => hashes.push((get(70, 1) as usize, Key::H12(get(0, 12) as u16))),
        5 => {
            hashes.push((0, Key::H12(get(0, 12) as u16)));
            hashes.push((1, Key::H22(get(12, 22))));
        }
        _ => {}
    }
    hashes
}

pub(super) fn call_positions(words: &[&str]) -> &'static [usize] {
    match words {
        [_, "RR73;", _, _, ..] => &[0, 2, 3],
        ["TU;", _, _, ..] => &[1, 2],
        ["CQ", modifier, _, ..] if !super::ft_call(modifier) && !modifier.starts_with('<') => &[2],
        ["CQ" | "QRZ" | "DE", _, ..] => &[1],
        [_, _, ..] => &[0, 1],
        [_] => &[0],
        [] => &[],
    }
}

impl Table {
    pub(super) fn process_message(&mut self, message: &mut String, bits: Option<u128>, now: i64) {
        if bits.is_some_and(|b| matches!(b & 63, 0 | 40)) {
            return; // free text or telemetry
        }
        let words: Vec<_> = message.split_ascii_whitespace().collect();
        let positions = if bits.is_some_and(|b| b & 63 == 48) {
            &[0][..]
        } else {
            call_positions(&words)
        };
        // A text-only decoder cannot distinguish short free text from a QSO.
        let learn = bits.is_some()
            || message.contains('<')
            || message.len() > 13
            || parse_message(message).is_some()
            || matches!(words.as_slice(), [a, b] if super::ft_call(a) && super::ft_call(b));
        let resolved = bits.filter(|_| message.contains('<')).map(|bits| {
            let mut resolved = words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
            for (i, key) in fields(bits) {
                if let Some(token) = resolved.get_mut(i)
                    && token.starts_with('<')
                    && token.ends_with('>')
                {
                    *token = format!("<{}>", self.lookup(key).unwrap_or("..."));
                }
            }
            resolved.join(" ")
        });
        if learn {
            for &i in positions {
                if let Some(word) = words.get(i) {
                    self.learn(word, now);
                }
            }
        }
        if let Some(resolved) = resolved {
            *message = resolved;
        }
    }
}

fn matches_message(payload: Payload, text: &str) -> bool {
    let bits = payload.bits();
    let words = text.split_ascii_whitespace();
    if !fields(bits).iter().map(|(i, _)| *i).eq(words
        .clone()
        .enumerate()
        .filter_map(|(i, w)| w.starts_with('<').then_some(i)))
    {
        return false;
    }
    if let Some(rendered) = payload.message() {
        fn mask(token: &str) -> &str {
            if token.starts_with('<') {
                "<...>"
            } else {
                token
            }
        }
        return words
            .map(mask)
            .eq(rendered.as_str().split_ascii_whitespace().map(mask));
    }
    // esftx leaves contest layouts as raw bits. Check the entire visible
    // EU VHF exchange, including the mixed-radix six-character locator.
    if bits & 7 == 5 {
        let mut grid = (bits >> 3) & 0x1ff_ffff;
        let mut locator = [0; 6];
        for (i, radix) in [18, 18, 10, 10, 24, 24].into_iter().enumerate().rev() {
            locator[i] = if radix == 10 { b'0' } else { b'A' } + (grid % radix) as u8;
            grid /= radix;
        }
        let roger = if bits & (1 << 42) != 0 { "R " } else { "" };
        let report = 52 + ((bits >> 39) & 7);
        let serial = (bits >> 28) & 2047;
        return grid == 0
            && words.skip(2).collect::<Vec<_>>().join(" ")
                == format!(
                    "{roger}{report}{serial:04} {}",
                    String::from_utf8_lossy(&locator)
                );
    }
    true
}

// Stock jt9 drops the hash values. Search just the occupied subbands in the
// same PCM slot, accepting only a unique LDPC/CRC-verified match to a jt9 row.
pub(super) fn recover(records: &[Decode], bits: &mut [Option<u128>], pcm: &[i16], cancel: &Cancel) {
    if pcm.is_empty() {
        return;
    }
    let mut candidates = Vec::new();
    let mut centers = Vec::new();
    for (record, payload) in records.iter().zip(bits) {
        if payload.is_some() || !record.message.contains("<...>") {
            continue;
        }
        let mode = if record.mode == Mode::Ft8 {
            esftx::Mode::Ft8
        } else {
            esftx::Mode::Ft4
        };
        let center = (record.df_hz + 30).clamp(500, 5500) as u16;
        if !centers.iter().any(|&c| center.abs_diff(c) < 300) {
            centers.push(center);
            let mut rx = NarrowReceiver::new(Config::new(mode, SampleRate::Hz12000), center);
            rx.push(pcm);
            rx.start_decode(25);
            let mut osd = Osd::new().with_order(2).with_budget(3);
            while rx.decode_step_with_osd(&mut osd, |signal, data| {
                candidates.push((signal.hz, signal.start_ms, data))
            }) {
                if cancel.is_cancelled() {
                    return;
                }
            }
        }
        let mut matches = candidates.iter().filter(|&&(hz, start, data)| {
            (hz - record.df_hz as f32).abs() < 3.0
                && (start as f64 - (record.dt_s + 0.5) * 1000.).abs() < 120.
                && matches_message(data, &record.message)
        });
        if let Some(&(_, _, data)) = matches.next()
            && matches.all(|other| other.2 == data)
        {
            *payload = Some(data.bits());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_another_contest_exchange_at_the_same_frequency() {
        // WSJT-X ft8code "<PA9XYZ> <G4ABC> 580256 KP40HU".
        let payload = Payload::from_bits(
            0b10000111101100101010110110010100110110001000000000101010111011110110111100101,
        )
        .unwrap();
        assert!(matches_message(payload, "<...> <...> 580256 KP40HU"));
        for different in [
            "<...> <...> R 580256 KP40HU",
            "<...> <...> 580255 KP40HU",
            "<...> <...> 580256 KP40HV",
        ] {
            assert!(!matches_message(payload, different));
        }
    }
}
