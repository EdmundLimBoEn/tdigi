use std::{
    collections::BTreeMap,
    io::Read,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;
mod outbox;
pub use outbox::*;
mod credentials;
pub use credentials::*;

const PAGE_SIZE: usize = 250;
const MAX_RESPONSE: u64 = 8 * 1024 * 1024;
const MAX_RECORDS: usize = 1_000_000;
const MAX_LOG_BYTES: usize = 64 * 1024 * 1024;
const ENDPOINT: &str = "https://logbook.qrz.com/api";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Network,
    Authentication,
    Service,
    Malformed,
    Keychain,
    InvalidKey,
}

pub struct Record {
    pub logid: u64,
    pub adif: String,
    pub confirmed: bool,
}

pub struct Client {
    http: reqwest::blocking::Client,
    endpoint: String,
    last_request: Option<Instant>,
    interval: Duration,
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn key_entry() -> Result<keyring::Entry, Error> {
    #[cfg(test)]
    if let Ok(service) = std::env::var("TDIGI_QRZ_TEST_SERVICE")
        && service.starts_with("systems.edmundlim.tdigi.qrz.test.")
    {
        return keyring::Entry::new(&service, "logbook").map_err(|_| Error::Keychain);
    }
    keyring::Entry::new("systems.edmundlim.tdigi.qrz", "logbook").map_err(|_| Error::Keychain)
}

pub fn validate_key(key: &str) -> Result<(), Error> {
    if key.is_empty() || key.len() > 256 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::InvalidKey);
    }
    Ok(())
}

fn native_save_key(key: &str) -> Result<(), Error> {
    validate_key(key)?;
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        key_entry()?.set_password(key).map_err(|_| Error::Keychain)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Err(Error::Keychain)
    }
}

fn native_load_key() -> Result<Option<Zeroizing<String>>, Error> {
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        match key_entry()?.get_password() {
            Ok(key) => Ok(Some(Zeroizing::new(key))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::Keychain),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Err(Error::Keychain)
    }
}

fn native_delete_key() -> Result<(), Error> {
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        match key_entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::Keychain),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        Err(Error::Keychain)
    }
}

pub fn message(error: Error) -> &'static str {
    match error {
        Error::Network => "QRZ connection failed. Check your network.",
        Error::Authentication => "QRZ denied access. Check your API key.",
        Error::Service => "QRZ service error. Try again later.",
        Error::Malformed => INVALID_RESPONSE,
        Error::Keychain => "Keychain unavailable. Unlock it and try again.",
        Error::InvalidKey => "Invalid QRZ key. Check the key and try again.",
    }
}

impl Client {
    pub fn new() -> Result<Self, Error> {
        let _ = rustls::ClientConfig::builder();
        let http = reqwest::blocking::Client::builder()
            .user_agent(concat!("TDIGI/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Error::Network)?;
        Ok(Self {
            http,
            endpoint: ENDPOINT.into(),
            last_request: None,
            interval: Duration::from_secs(1),
        })
    }

    fn request(
        &mut self,
        key: &str,
        action: &str,
        option: Option<&str>,
    ) -> Result<BTreeMap<String, String>, Error> {
        if let Some(last) = self.last_request {
            std::thread::sleep(self.interval.saturating_sub(last.elapsed()));
        }
        self.last_request = Some(Instant::now());
        let mut form = vec![("KEY", key), ("ACTION", action)];
        if let Some(option) = option {
            form.push((if action == "INSERT" { "ADIF" } else { "OPTION" }, option));
        }
        let response = self
            .http
            .post(&self.endpoint)
            .form(&form)
            .send()
            .map_err(|_| Error::Network)?;
        if !response.status().is_success() {
            return Err(Error::Network);
        }
        let mut body = Vec::new();
        response
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut body)
            .map_err(|_| Error::Network)?;
        if body.len() as u64 > MAX_RESPONSE {
            return Err(Error::Malformed);
        }
        let mut fields = parse_response(action, &body)?;
        if let Some(reason) = fields.get_mut("REASON") {
            reason.retain(|c| !c.is_control());
            if reason.contains(key) {
                *reason = message(Error::Service).into();
            }
        }
        Ok(fields)
    }

    pub fn status(&mut self, key: &str) -> Result<String, String> {
        validate_key(key).map_err(message)?;
        let mut fields = self.request(key, "STATUS", None).map_err(message)?;
        if let Some(data) = fields.remove("DATA") {
            fields.extend(url::form_urlencoded::parse(data.as_bytes()).into_owned());
        }
        let find = |names: &[&str]| {
            names.iter().find_map(|name| {
                fields
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v)
            })
        };
        let owner = find(&[
            "OWNER",
            "BOOKOWNER",
            "BOOK_OWNER",
            "CALLSIGN",
            "CALL",
            "BOOKCALL",
            "USERNAME",
        ])
        .filter(|s| !s.is_empty() && !s.contains(key))
        .ok_or_else(|| message(Error::Malformed))?;
        let count = find(&[
            "QSO_COUNT",
            "QSOS",
            "TOTAL_QSOS",
            "QSOCOUNT",
            "TOTAL",
            "COUNT",
            "QSO",
        ])
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| message(Error::Malformed))?;
        Ok(format!("{owner} · {count} QSOs"))
    }

    fn insert(&mut self, key: &str, adif: &str) -> Result<(), String> {
        validate_key(key).map_err(message)?;
        let fields = self.request(key, "INSERT", Some(adif)).map_err(message)?;
        let reason = fields.get("REASON").map(|s| s.trim()).unwrap_or_default();
        match fields["RESULT"].as_str() {
            "OK" | "REPLACE" => Ok(()),
            "FAIL" if reason.to_ascii_lowercase().contains("duplicate") => Ok(()),
            "AUTH" => Err(message(Error::Authentication).into()),
            _ if !reason.is_empty() => Err(reason.chars().take(200).collect()),
            _ => Err(message(Error::Service).into()),
        }
    }

    pub fn fetch(&mut self, key: &str) -> Result<Vec<Record>, Error> {
        validate_key(key)?;
        self.request(key, "STATUS", None)?;
        let mut records = Vec::new();
        let mut bytes = 0_usize;
        let mut contacts = FetchCursor::default();
        loop {
            let after = contacts.after;
            let option = format!("MAX:{PAGE_SIZE},AFTERLOGID:{after},TYPE:ADIF,STATUS:ALL");
            let response = self.request(key, "FETCH", Some(&option))?;
            let mut page = parse_adif(response.get("ADIF").map(String::as_str).unwrap_or(""))?;
            let n = page.len();
            contacts.validate_page(&response, n)?;
            page.sort_unstable_by_key(|(id, _)| *id);
            for (id, adif) in page {
                contacts.advance(id)?;
                bytes = bytes.checked_add(adif.len()).ok_or(Error::Malformed)?;
                if bytes > MAX_LOG_BYTES || records.len() >= MAX_RECORDS {
                    return Err(Error::Malformed);
                }
                records.push(Record {
                    logid: id,
                    adif,
                    confirmed: false,
                });
            }
            if n < PAGE_SIZE {
                break;
            }
        }
        let mut confirmed = FetchCursor::default();
        loop {
            let after = confirmed.after;
            let option = format!("MAX:{PAGE_SIZE},AFTERLOGID:{after},TYPE:LOGIDS,STATUS:CONFIRMED");
            let response = self.request(key, "FETCH", Some(&option))?;
            let ids = response.get("LOGIDS").map(String::as_str).unwrap_or("");
            let mut ids: Vec<u64> = if ids.is_empty() {
                Vec::new()
            } else {
                ids.split(',')
                    .map(|id| id.parse().map_err(|_| Error::Malformed))
                    .collect::<Result<_, _>>()?
            };
            let n = ids.len();
            confirmed.validate_page(&response, n)?;
            ids.sort_unstable();
            for id in ids {
                confirmed.advance(id)?;
                let index = records
                    .binary_search_by_key(&id, |record| record.logid)
                    .map_err(|_| Error::Malformed)?;
                records[index].confirmed = true;
            }
            if n < PAGE_SIZE {
                break;
            }
        }
        Ok(records)
    }
}

#[derive(Default)]
struct FetchCursor {
    after: u64,
    remaining: usize,
}

impl FetchCursor {
    fn validate_page(
        &mut self,
        response: &BTreeMap<String, String>,
        returned: usize,
    ) -> Result<(), Error> {
        let count: usize = response
            .get("COUNT")
            .ok_or(Error::Malformed)?
            .parse()
            .map_err(|_| Error::Malformed)?;
        if returned != count.min(PAGE_SIZE) || count > MAX_RECORDS {
            return Err(Error::Malformed);
        }
        // COUNT covers all matches from AFTERLOGID. A full page can raise
        // the lower bound, but a later page cannot cancel a promised tail.
        self.remaining = self.remaining.max(count) - returned;
        if returned < PAGE_SIZE && self.remaining != 0 {
            return Err(Error::Malformed);
        }
        Ok(())
    }

    fn advance(&mut self, id: u64) -> Result<(), Error> {
        if id < self.after {
            return Err(Error::Malformed);
        }
        self.after = id.checked_add(1).ok_or(Error::Malformed)?;
        Ok(())
    }
}

fn parse_response(action: &str, body: &[u8]) -> Result<BTreeMap<String, String>, Error> {
    let text = std::str::from_utf8(body).map_err(|_| Error::Malformed)?;
    let mut fields = BTreeMap::new();
    for (key, value) in url::form_urlencoded::parse(text.trim().as_bytes()) {
        if fields
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(Error::Malformed);
        }
    }
    match fields.get("RESULT").map(String::as_str) {
        Some("OK") => Ok(fields),
        Some("FAIL" | "AUTH" | "REPLACE") if action == "INSERT" => Ok(fields),
        Some("AUTH") => Err(Error::Authentication),
        Some("FAIL") if action == "STATUS" => Err(Error::InvalidKey),
        Some("FAIL") => Err(Error::Service),
        _ => Err(Error::Malformed),
    }
}

fn parse_adif(input: &str) -> Result<Vec<(u64, String)>, Error> {
    let mut pos = 0;
    let mut record_start = 0;
    let mut header = crate::adif::HeaderState::default();
    let mut header_fields = std::collections::HashSet::new();
    let mut logid = None;
    let mut has_fields = false;
    let mut records = Vec::new();
    while pos < input.len() {
        if input[pos..].trim().is_empty() {
            break;
        }
        let start = input[pos..]
            .find('<')
            .map(|i| i + pos)
            .ok_or(Error::Malformed)?;
        if !input[pos..start].trim().is_empty() && has_fields {
            return Err(Error::Malformed);
        }
        let end = input[start..]
            .find('>')
            .map(|i| i + start)
            .ok_or(Error::Malformed)?;
        let tag = &input[start + 1..end];
        pos = end + 1;
        if tag.eq_ignore_ascii_case("eoh") {
            header.end_header().map_err(|_| Error::Malformed)?;
            record_start = pos;
            has_fields = false;
            continue;
        }
        if tag.eq_ignore_ascii_case("eor") {
            let id = logid.take().ok_or(Error::Malformed)?;
            records.push((id, input[record_start..pos].to_owned()));
            record_start = pos;
            has_fields = false;
            continue;
        }
        let mut parts = tag.split(':');
        let name = parts.next().ok_or(Error::Malformed)?;
        let len: usize = parts
            .next()
            .ok_or(Error::Malformed)?
            .parse()
            .map_err(|_| Error::Malformed)?;
        if name.is_empty() || parts.clone().count() > 1 {
            return Err(Error::Malformed);
        }
        let value_end = pos
            .checked_add(len)
            .filter(|end| *end <= input.len() && input.is_char_boundary(*end))
            .ok_or(Error::Malformed)?;
        // The core reader checks every contact but never sees a stripped page header.
        if record_start == 0 && !header_fields.insert(name.trim().to_ascii_uppercase()) {
            return Err(Error::Malformed);
        }
        header.observe_field(name.trim());
        if name.eq_ignore_ascii_case("APP_QRZLOG_LOGID") {
            if logid.is_some() {
                return Err(Error::Malformed);
            }
            logid = Some(
                input[pos..value_end]
                    .parse()
                    .map_err(|_| Error::Malformed)?,
            );
        }
        has_fields = true;
        pos = value_end;
    }
    if has_fields || logid.is_some() {
        return Err(Error::Malformed);
    }
    Ok(records)
}

const INVALID_RESPONSE: &str = "Unexpected QRZ response. Try again later.";
pub fn records_to_qsos(
    records: Vec<Record>,
    parse: impl FnOnce(&str) -> Result<Vec<crate::adif::AdifRecord>, &'static str>,
) -> Result<Vec<crate::awards::Qso>, &'static str> {
    let input: String = records.iter().map(|record| record.adif.as_str()).collect();
    let parsed = parse(&input).map_err(|_| INVALID_RESPONSE)?;
    if parsed.len() != records.len() {
        return Err(INVALID_RESPONSE);
    }
    let mut qsos = Vec::with_capacity(records.len());
    for (record, parsed) in records.into_iter().zip(parsed) {
        if parsed.qrz_log_id != Some(record.logid) {
            return Err(INVALID_RESPONSE);
        }
        let Some(mut qso) = parsed.into_contact() else {
            continue;
        };
        qso.confirmed = record.confirmed;
        qsos.push(qso);
    }
    Ok(qsos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    fn response(fields: &[(&str, &str)]) -> String {
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish()
    }

    pub(super) fn server(replies: Vec<String>) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            let mut requests = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut bytes = Vec::new();
                let (header_end, length) = loop {
                    let mut buffer = [0; 4096];
                    let n = stream.read(&mut buffer).unwrap();
                    assert_ne!(n, 0);
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        break (end + 4, length);
                    }
                };
                while bytes.len() < header_end + length {
                    let mut buffer = [0; 4096];
                    let n = stream.read(&mut buffer).unwrap();
                    assert_ne!(n, 0);
                    bytes.extend_from_slice(&buffer[..n]);
                }
                requests.push(
                    String::from_utf8(bytes[header_end..header_end + length].to_vec()).unwrap(),
                );
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.len(),
                    reply
                )
                .unwrap();
            }
            requests
        });
        (format!("http://{address}/api"), worker)
    }

    pub(super) fn mock_client(endpoint: String) -> Client {
        let mut client = Client::new().unwrap();
        client.endpoint = endpoint;
        client.interval = Duration::ZERO;
        client
    }

    fn adif(id: u64) -> String {
        let id = id.to_string();
        format!(
            "<CALL:5>K1ABC<QSO_DATE:8>20261209<TIME_ON:4>1234<BAND:3>20m<MODE:3>FT8<DXCC:3>291<STATE:2>CT<CQZ:1>5<GRIDSQUARE:4>FN31<APP_QRZLOG_LOGID:{}>{id}<EOR>",
            id.len()
        )
    }

    #[test]
    fn reject_controls_before_replacing_a_logbook_key() {
        for byte in (0u8..=32).chain([127]) {
            let key = format!("first{}second", char::from(byte));
            assert_eq!(validate_key(&key), Err(Error::InvalidKey), "byte {byte}");
        }
        for key in ["", " leading", "trailing ", "non-ASCII-ä", &"A".repeat(257)] {
            assert_eq!(validate_key(key), Err(Error::InvalidKey));
        }
        assert_eq!(validate_key("ABCD-0123-4567-89AB"), Ok(()));
        assert_eq!(validate_key(&"Z".repeat(256)), Ok(()));
    }

    #[test]
    fn malformed_stored_key_never_reaches_the_logbook() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut client = mock_client(format!("http://{}/", listener.local_addr().unwrap()));
        client.http = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        for key in ["first\0second", "first second", "first\nsecond"] {
            assert_eq!(client.fetch(key).err(), Some(Error::InvalidKey));
        }
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn swl_reports_keep_qrz_ids_aligned_but_never_confirm_contacts() {
        assert!(parse_adif(&format!("<sWl:1>Y<EOH>{}", adif(1))).is_err());
        let report = adif(2).replace("<EOR>", "<SWL:1>Y<EOR>");
        let other = adif(3).replace("K1ABC", "K1XYZ");
        let page = format!("{}{report}{other}", adif(1));
        let (endpoint, worker) = server(vec![
            response(&[("RESULT", "OK"), ("DATA", "book")]),
            response(&[("RESULT", "OK"), ("COUNT", "3"), ("ADIF", &page)]),
            response(&[("RESULT", "OK"), ("COUNT", "2"), ("LOGIDS", "2,3")]),
        ]);
        let records = mock_client(endpoint).fetch("test-key").unwrap();
        worker.join().unwrap();
        let countries = crate::dxcc::CountryFile::bundled();
        let parse = |s: &str| crate::adif::parse_records(s, &countries).map_err(|_| "invalid");
        let qsos = records_to_qsos(records, parse).unwrap();
        let contacts: Vec<_> = qsos
            .iter()
            .map(|q| (q.call.as_str(), q.confirmed))
            .collect();
        assert_eq!(contacts, [("K1ABC", false), ("K1XYZ", true)]);

        let invalid = Record {
            logid: 2,
            adif: report.replace("<CALL:5>K1ABC", "<CALL:5>K!ABC"),
            confirmed: false,
        };
        assert!(records_to_qsos(vec![invalid], parse).is_err());

        let mismatch = Record {
            logid: 42,
            adif: report,
            confirmed: true,
        };
        assert!(records_to_qsos(vec![mismatch], parse).is_err());
    }

    #[test]
    fn fetches_all_pages_and_marks_confirmed() {
        // Sync resolves confirmation from the current ID list even if the
        // ADIF snapshot disagrees in either direction.
        let mut first = adif(1).replace("<EOR>", "<APP_QRZLOG_STATUS:1>N<EOR>");
        first.push_str(&adif(2).replace("<EOR>", "<APP_QRZLOG_STATUS:1>C<EOR>"));
        first.extend((3..=250).map(adif));
        let second = adif(251);
        let (endpoint, worker) = server(vec![
            response(&[("RESULT", "OK"), ("DATA", "book")]),
            response(&[("RESULT", "OK"), ("COUNT", "251"), ("ADIF", &first)]),
            response(&[("RESULT", "OK"), ("COUNT", "1"), ("ADIF", &second)]),
            response(&[("RESULT", "OK"), ("COUNT", "2"), ("LOGIDS", "1,251")]),
        ]);
        let records = mock_client(endpoint).fetch("test-key").unwrap();
        assert_eq!(records.len(), 251);
        assert!(records[0].confirmed && records[250].confirmed && !records[1].confirmed);
        assert_eq!(records[250].adif, second);
        let countries = crate::dxcc::CountryFile::bundled();
        let qsos = records_to_qsos(records, |input| {
            crate::adif::parse_records(input, &countries).map_err(|_| "invalid")
        })
        .unwrap();
        assert_eq!(qsos.len(), 251);
        assert!(qsos[0].confirmed && !qsos[1].confirmed && qsos[250].confirmed);
        assert_eq!(qsos[0].state.as_deref(), Some("CT"));
        assert_eq!(qsos[0].cq_zone, Some(5));
        assert_eq!(qsos[0].grid.as_deref(), Some("FN31"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("awards.json");
        let mut store = crate::awards::AwardStore::default();
        store.replace_source_and_save(&path, "qrz", qsos).unwrap();
        let cached = crate::awards::AwardStore::load(&path).unwrap();
        assert!(cached.status(291, "20m", "FT8").band_mode_confirmed);
        let requests = worker.join().unwrap();
        let parsed: BTreeMap<_, _> = url::form_urlencoded::parse(requests[2].as_bytes())
            .into_owned()
            .collect();
        assert_eq!(
            parsed.get("OPTION").unwrap(),
            "MAX:250,AFTERLOGID:251,TYPE:ADIF,STATUS:ALL"
        );
    }

    #[test]
    fn a_short_last_page_must_account_for_earlier_counts() {
        let first = (1..=250).map(adif).collect::<String>();
        let ids = (1..=250)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let status = response(&[("RESULT", "OK")]);
        let page = response(&[("RESULT", "OK"), ("COUNT", "251"), ("ADIF", &first)]);
        let empty = response(&[("RESULT", "OK"), ("COUNT", "0")]);
        for replies in [
            vec![status.clone(), page.clone(), empty.clone()],
            vec![
                status,
                page,
                response(&[("RESULT", "OK"), ("COUNT", "1"), ("ADIF", &adif(251))]),
                response(&[("RESULT", "OK"), ("COUNT", "251"), ("LOGIDS", &ids)]),
                empty,
            ],
        ] {
            let (endpoint, worker) = server(replies);
            let result = mock_client(endpoint).fetch("test-key");
            worker.join().unwrap();
            assert!(matches!(result, Err(Error::Malformed)));
        }
    }

    #[test]
    fn an_exact_page_can_end_and_a_later_page_can_grow() {
        let first = (1..=250).map(|n| adif(2 * n)).collect::<String>();
        for extra in [0, 1] {
            let last = if extra == 1 { adif(701) } else { String::new() };
            let (endpoint, worker) = server(vec![
                response(&[("RESULT", "OK")]),
                response(&[("RESULT", "OK"), ("COUNT", "250"), ("ADIF", &first)]),
                response(&[
                    ("RESULT", "OK"),
                    ("COUNT", &extra.to_string()),
                    ("ADIF", &last),
                ]),
                response(&[("RESULT", "OK"), ("COUNT", "1"), ("LOGIDS", "500")]),
            ]);
            let records = mock_client(endpoint).fetch("test-key").unwrap();
            worker.join().unwrap();
            assert_eq!(records.len(), 250 + extra);
            assert!(records[249].confirmed);
        }
    }

    #[test]
    fn refuses_auth_partial_and_invalid_adif() {
        let (endpoint, worker) = server(vec![response(&[("RESULT", "AUTH")])]);
        assert!(matches!(
            mock_client(endpoint).fetch("sensitive"),
            Err(Error::Authentication)
        ));
        worker.join().unwrap();
        let (endpoint, worker) = server(vec![
            response(&[("RESULT", "OK")]),
            response(&[("RESULT", "OK"), ("COUNT", "251"), ("ADIF", &adif(1))]),
        ]);
        assert!(matches!(
            mock_client(endpoint).fetch("sensitive"),
            Err(Error::Malformed)
        ));
        worker.join().unwrap();
        let (endpoint, worker) = server(vec![
            response(&[("RESULT", "OK")]),
            response(&[
                ("RESULT", "OK"),
                ("COUNT", "1"),
                ("ADIF", "<CALL:99>K1ABC<EOR>"),
            ]),
        ]);
        assert!(matches!(
            mock_client(endpoint).fetch("sensitive"),
            Err(Error::Malformed)
        ));
        worker.join().unwrap();
        assert!(parse_adif("<CALL:99>K1ABC<EOR>").is_err());
        assert!(parse_adif("<APP_QRZLOG_LOGID:1>1").is_err());
    }

    #[test]
    fn a_misplaced_header_cannot_hide_a_contact_from_the_page_count() {
        let complete = adif(2);
        let header = "QRZ <adif_ver:5>3.1.5<PROGRAMID:5><EOH><EOH>";
        assert_eq!(
            parse_adif(&format!("{header}{complete}")).unwrap(),
            [(2, complete.clone())]
        );
        for first in [
            "<call:4>W1AW",
            "Log <PROGRAMID:1>A<programid:1>B",
            "<APP_QRZLOG_LOGID:1>1",
            "<App_QrzLog_Status:1>C",
            "<APP_QRZLOG_QSLDATE:8>20261211",
            "<QSL_RCVD:1>Y",
            "<LoTw_QsL_RcVd:1>v",
            "<DCL_QSL_RCVD:1>Y",
            header,
        ] {
            assert!(
                parse_adif(&format!("{first}<eOh>{complete}")).is_err(),
                "{first}"
            );
        }
        let broken = format!("{}<EOH>{complete}", adif(1).trim_end_matches("<EOR>"));
        let (endpoint, worker) = server(vec![
            response(&[("RESULT", "OK")]),
            response(&[("RESULT", "OK"), ("COUNT", "1"), ("ADIF", &broken)]),
        ]);
        assert!(matches!(
            mock_client(endpoint).fetch("fixture"),
            Err(Error::Malformed)
        ));
        worker.join().unwrap();
    }

    #[test]
    fn fail_means_invalid_key_only_for_status() {
        let status = response(&[("RESULT", "OK")]);
        let contacts = response(&[("RESULT", "OK"), ("COUNT", "1"), ("ADIF", &adif(1))]);
        let fail = response(&[
            ("RESULT", "FAIL"),
            ("REASON", "fixture-secret included by server"),
        ]);
        for (replies, expected) in [
            (vec![fail.clone()], Error::InvalidKey),
            (vec![status.clone(), fail.clone()], Error::Service),
            (vec![status, contacts, fail], Error::Service),
        ] {
            let (endpoint, worker) = server(replies);
            let error = mock_client(endpoint).fetch("fixture-secret").err();
            assert_eq!(error, Some(expected));
            worker.join().unwrap();
        }
    }

    #[test]
    fn fuzz_parser_with_short_mutated_inputs() {
        let seed = adif(123);
        let mut random = 0x763a_3b91_u64;
        for _ in 0..10_000 {
            let mut bytes = seed.as_bytes().to_vec();
            for _ in 0..4 {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                let index = random as usize % bytes.len();
                bytes[index] = (random >> 16) as u8;
            }
            for action in ["STATUS", "FETCH"] {
                let _ = parse_response(action, &bytes);
            }
            if let Ok(input) = std::str::from_utf8(&bytes) {
                let _ = parse_adif(input);
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn assert_no_plaintext(secret: &str) {
        fn check_directory(path: &std::path::Path, secret: &[u8]) {
            for entry in std::fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    check_directory(&entry.path(), secret);
                } else if kind.is_file() {
                    let bytes = std::fs::read(entry.path()).unwrap();
                    assert!(!bytes.windows(secret.len()).any(|window| window == secret));
                }
            }
        }
        let root = std::path::PathBuf::from(std::env::var_os("TDIGI_QRZ_TEST_DIRECTORY").unwrap());
        for dir in ["home", "data", "config", "runtime"] {
            check_directory(&root.join(dir), secret.as_bytes());
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "requires an isolated test service and an unlocked credential store"]
    fn isolated_secret_service_roundtrip() {
        let service = std::env::var("TDIGI_QRZ_TEST_SERVICE").unwrap();
        assert!(service.starts_with("systems.edmundlim.tdigi.qrz.test."));
        let secret = std::env::var("TDIGI_QRZ_TEST_SECRET").unwrap();
        assert!(native_save_key(&secret).is_ok());
        assert_eq!(native_save_key("bad\tkey"), Err(Error::InvalidKey));
        assert!(
            native_load_key()
                .unwrap()
                .is_some_and(|value| value.as_str() == secret)
        );
        #[cfg(target_os = "linux")]
        assert_no_plaintext(&secret);
        assert!(native_delete_key().is_ok());
        assert!(native_load_key().unwrap().is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run scripts/smoke-qrz-keychain.py with an unavailable D-Bus session"]
    fn unavailable_secret_service_fails_closed() {
        let service = std::env::var("TDIGI_QRZ_TEST_SERVICE").unwrap();
        assert!(service.starts_with("systems.edmundlim.tdigi.qrz.test."));
        let secret = std::env::var("TDIGI_QRZ_TEST_SECRET").unwrap();
        assert!(matches!(native_save_key(&secret), Err(Error::Keychain)));
        assert!(matches!(native_load_key(), Err(Error::Keychain)));
        assert_no_plaintext(&secret);
    }
}
