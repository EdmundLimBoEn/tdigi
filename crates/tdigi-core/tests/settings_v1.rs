use serde_json::Value;
use tdigi_core::settings::Settings;

const GOLDEN: &str = include_str!("fixtures/settings-v1-full.yaml");
const KIWI: &str = r#"swl: true
source:
  type: web_sdr
  url: "ws://localhost:8073"
  rate: 12000
  freq_hz: 14074000
  opted_in: true
  allow_shared_receiver: false
slices: [{name: ft8, mode: FT8, offset_hz: 0, decoder: jt9}]
"#;

#[test]
fn full_v1_profile_keeps_its_keys_and_values() {
    let settings = Settings::parse(GOLDEN).expect("load the original v1 profile");
    let saved = serde_saphyr::to_string(&settings).unwrap();
    let yaml_value = |yaml| serde_saphyr::from_str::<Value>(yaml).unwrap();
    assert_eq!(yaml_value(GOLDEN), yaml_value(&saved));

    let reloaded = Settings::parse(&saved).expect("reload the saved v1 profile");
    assert_eq!(
        serde_json::to_value(&settings).unwrap(),
        serde_json::to_value(&reloaded).unwrap()
    );
}

fn boolean_count(value: &Value) -> usize {
    match value {
        Value::Bool(_) => 1,
        Value::Array(items) => items.iter().map(boolean_count).sum(),
        Value::Object(fields) => fields.values().map(boolean_count).sum(),
        _ => 0,
    }
}

fn bare_boolean(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let value = line
        .rsplit_once(": ")
        .map(|(_, value)| value)
        .or_else(|| line.strip_prefix("- "))?;
    matches!(value, "true" | "false").then_some(value)
}

#[test]
fn saved_profile_booleans_reject_text() {
    let corpus = [
        ("settings-v1-full.yaml", GOLDEN),
        (
            "m1-rtl-tcp.yaml",
            include_str!("../../../examples/m1-rtl-tcp.yaml"),
        ),
        (
            "m2-soapy.yaml",
            include_str!("../../../examples/m2-soapy.yaml"),
        ),
        (
            "m1-file.yaml",
            include_str!("../../../examples/m1-file.yaml"),
        ),
        ("KiwiSDR", KIWI),
    ];
    let mut accepted = Vec::new();
    for (name, input) in corpus {
        let settings = Settings::parse(input).unwrap_or_else(|err| panic!("{name}: {err}"));
        let saved = serde_saphyr::to_string(&settings).unwrap();
        Settings::parse(&saved).unwrap_or_else(|err| panic!("{name}: unquoted control: {err}"));

        let lines: Vec<_> = saved.split('\n').collect();
        let switches: Vec<_> = lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| bare_boolean(line).map(|value| (index, *line, value)))
            .collect();
        // Count typed bools independently so quoted or missed YAML leaves cannot pass unnoticed.
        let expected = boolean_count(&serde_json::to_value(&settings).unwrap());
        assert!(expected > 0, "{name}: expected at least swl");
        assert_eq!(
            switches.len(),
            expected,
            "{name}: expected bare YAML bools:\n{saved}"
        );

        for (index, line, value) in switches {
            let prefix = line.strip_suffix(value).unwrap();
            let mut forms = Vec::new();
            for text in [
                format!("'{value}'"),
                format!("\"{value}\""),
                format!("!!str {value}"),
            ] {
                let replacement = format!("{prefix}{text}");
                let mut mutated = lines.clone();
                mutated[index] = &replacement;
                if Settings::parse(&mutated.join("\n")).is_ok() {
                    forms.push(text);
                }
            }
            if !forms.is_empty() {
                accepted.push(format!(
                    "{name}:{}: {} accepted {}",
                    index + 1,
                    line.trim(),
                    forms.join(", ")
                ));
            }
        }
    }
    assert!(
        accepted.is_empty(),
        "Saved booleans accepted text. Add #[serde(deserialize_with = \"strict_bool\")] or the receiver option equivalent:\n{}",
        accepted.join("\n")
    );
}
