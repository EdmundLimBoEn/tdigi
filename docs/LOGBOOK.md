# Local QSO log

Choose **QSO log** on the activity toolbar. Use **Log completed QSO…** to enter a contact manually or start from a decoded call in Call history. Check UTC times, reports and transmit frequency in Hz. Station callsign and grid default to the station profile. Use **Log QSO** to save. [QRZ uploads](SETTINGS.md) are off by default. **Upload to QRZ** requests one upload. If an announcement or upload fails after saving, the contact remains in the local log.

The desktop and CLI share `org.tdigi.desktop/contacts.sqlite3` under the OS application data directory. On Linux the default is `~/.local/share/org.tdigi.desktop/contacts.sqlite3`. Changes to this log leave award imports, existing QRZ uploads and queued copies alone.

| Task | Desktop | CLI |
| --- | --- | --- |
| Save | Log completed QSO… | `tdigi log-qso --settings config.yaml contact.json` |
| View | QSO log | `tdigi log list --limit 100 --offset 0` |
| Search any field | Search | `tdigi log search W1AW` |
| Check a file without saving | Check duplicates | `tdigi log import contacts.adi --check` |
| Import | Import ADIF | `tdigi log import contacts.adi` |
| Edit | Select a row and save changes | `tdigi log edit 17 1 QSL_RCVD=Y "COMMENT=Card received"` |
| Delete | Select a row and confirm deletion | `tdigi log delete 17 2` |
| Export | Export ADIF | `tdigi log export contacts.adi` |
| Back up | Back up database | `tdigi log backup contacts.sqlite3` |

List and search return JSON in reverse insertion order. Pass the contact ID and current revision to edit or delete. Editing increments the revision. If another window changed the contact, refresh first. Use `FIELD=` to clear an optional value. Edit frequencies in MHz. When changing bands, update both frequency and band. When changing to a mode without a submode, clear the submode.

For a standalone ADI file, keep the optional final path on [the existing command](SETTINGS.md). That path selects a separate file. TDIGI locks a sidecar, checks for duplicates and atomically replaces the file. The previous contents go to `.bak`. Import the file to include those contacts in the shared log.

## Import and export

TDIGI accepts UTF-8 ADI files up to 64 MiB. An invalid contact or incomplete record rolls back the import. SWL reports are skipped. The duplicate key uses station callsign (operator if absent), contacted call, UTC date and start time, band, mode and submode. HHMM compares as HHMM00. Existing rows win, including their comments and QSL status. Use edit to update confirmations.

The [ADIF 3.1.8 specification](https://www.adif.org/318/ADIF_318.htm) defines UTC dates and times, MHz frequencies and band boundaries. The log handles midnight rollover when TIME_OFF precedes TIME_ON and QSO_DATE_OFF is absent. FT4 and JS8 use MFSK plus a submode. CW and RTTY can stand alone. QSL sent accepts Y, N, R, Q or I. QSL received accepts Y, N, R or I. Imported verified status V exports as confirmed Y.

Desktop exports and snapshots go to Downloads. Choose a new filename in the CLI. ADI exports use printable ASCII, replacing non-ASCII characters with question marks and reporting the number of affected fields. The database preserves the original text, including character-counted Log4OM 2 fields. ADI interchange omits source headers, optional type indicators and user-defined field declarations. Use a database backup for a complete copy.

## Recovery

SQLite uses write-ahead logging and full synchronization. **Back up database** takes a consistent snapshot including committed changes in the WAL. Store a copy somewhere separate. For recovery, close TDIGI and stop CLI writes, move the current database and any matching `-wal` and `-shm` files together to a safe directory, then copy the snapshot to the original database path. Check the restored contacts before resuming logging.

## Repeating the independent checks

Use Python with `adif-io==0.6.1` on Linux. Save the [ADIF 3.1.8 HTML](https://www.adif.org/318/ADIF_318.htm) as `ADIF_318.htm`. The check reads the band limits from this file and uses an independent reader for the external records and TDIGI export. The sample files stay outside the repository.

| Name in the sample directory | Source |
| --- | --- |
| `wsjtx.adi` | [WSJT-X 2.5.4 export, two 70 cm contacts](https://github.com/df7cb/df7cb-log/blob/31e8951e6e79992cd2a252214a27f21f1bc94529/wsjtx/dn3aj_log.adi) |
| `log4om.adi`, `log4om-std.adi` | [Log4OM 2.36.1.0 exports with and without application fields](https://github.com/tcort/adif-notes/tree/32f5cbfe046a1068689d225b367c4acd4c8bd452/results/log4om-20250921-ki2d) |
| `jtdx.adi` | [JTDX ADIF::addQSOToFile](https://github.com/jtdx-project/jtdx/blob/2a0e2bea8c66c9ca94d2ea8034cf83a68cfa40eb/logbook/adif.cpp#L336-L389) compiled with Qt Core on Linux. Generate one FT4 contact with the arguments below. The writer labels its file WSJT-X ADIF Export. |

```cpp
auto on = QDateTime::fromString("2024-02-29T23:59:50Z", Qt::ISODate);
writer.addQSOToFile("K1ABC", "FN42", "FT4", "-04", "+05", on, on.addSecs(30),
                    "20m", "73", "Alex", "14.081520", "W1AW", "FN31pr", "10", true);
```

```sh
python3 scripts/check-qso-log.py "$CARGO_TARGET_DIR/debug/tdigi" /path/to/samples ADIF_318.htm
```
