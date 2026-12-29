// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::Value;

pub const BESIDE: &str = "$root/$dir/$name";
pub const TARGET: &str = "$root/target/$dir/$name";

pub fn trigger(settings: Option<&Value>) -> &str {
    settings
        .and_then(|s| s.get("exportPdf")?.as_str())
        .unwrap_or("never")
}

pub fn set_option(settings: &mut Option<Value>, key: &str, value: &str) -> bool {
    let data = settings.get_or_insert(Value::Null);
    if !data.is_object() && !data.is_null() {
        return false;
    }
    data[key] = Value::from(value);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn editing_the_export_trigger_preserves_other_server_settings() {
        let mut options =
            Some(json!({"outputPath": "$root/out/$name", "formatterMode": "typstyle"}));
        assert_eq!(trigger(options.as_ref()), "never");
        assert!(set_option(&mut options, "exportPdf", "onSave"));
        assert_eq!(trigger(options.as_ref()), "onSave");
        assert_eq!(
            options,
            Some(
                json!({"outputPath":"$root/out/$name", "formatterMode":"typstyle", "exportPdf":"onSave"})
            )
        );
        assert!(set_option(&mut options, "exportPdf", "onType"));
        assert_eq!(trigger(options.as_ref()), "onType");
    }

    #[test]
    fn output_can_be_changed_independently_and_invalid_settings_are_left_alone() {
        let mut options = None;
        assert!(set_option(&mut options, "outputPath", TARGET));
        assert!(set_option(&mut options, "exportPdf", "never"));
        assert_eq!(
            options,
            Some(json!({"outputPath":"$root/target/$dir/$name","exportPdf":"never"}))
        );
        let mut other = Some(json!(["keep"]));
        assert!(!set_option(&mut other, "exportPdf", "onSave"));
        assert_eq!(other, Some(json!(["keep"])));
    }
}

// Tinymist reads completion, lint and hint settings as nested JSON objects.
// A single change must not replace siblings set in settings.json.
pub fn preference<'a>(settings: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    let mut data = settings?;
    for part in key.split('.') {
        data = data.get(part)?;
    }
    Some(data)
}

pub fn set_preference(settings: &mut Option<Value>, key: &str, value: Value) -> bool {
    let mut data = settings.get_or_insert(Value::Null);
    for part in key.split('.') {
        if !data.is_null() && !data.is_object() {
            return false;
        }
        data = &mut data[part];
    }
    *data = value;
    true
}

#[cfg(test)]
#[test]
fn nested_options_preserve_types_and_siblings() {
    use serde_json::json;
    let mut config =
        Some(json!({"completion":{"postfix":false},"lint":"custom","fontPaths":["X"]}));
    assert!(set_preference(
        &mut config,
        "completion.symbol",
        json!("stepless")
    ));
    assert!(set_preference(
        &mut config,
        "formatterPrintWidth",
        json!(88)
    ));
    assert!(!set_preference(&mut config, "lint.enabled", json!(true)));
    assert_eq!(
        preference(config.as_ref(), "completion.postfix"),
        Some(&json!(false))
    );
    assert_eq!(
        config.unwrap(),
        json!({"completion":{"postfix":false,"symbol":"stepless"},"lint":"custom","formatterPrintWidth":88,"fontPaths":["X"]})
    );
}
