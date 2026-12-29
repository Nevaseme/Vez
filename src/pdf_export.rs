// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::Value;

pub const BESIDE: &str = "$root/$dir/$name";
pub const TARGET: &str = "$root/target/$dir/$name";

pub fn trigger(settings: Option<&Value>) -> &str {
    settings
        .and_then(|s| s.get("exportPdf")?.as_str())
        .unwrap_or("never")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreferenceIssue {
    Parent,
    Boolean,
    Integer,
    Text,
}

// Tinymist also accepts settings outside Vez's presets, including other
// positive line widths. Validate types without restricting valid extensions.
pub fn preference_issue(
    settings: Option<&Value>,
    key: &str,
    default: &str,
) -> Option<PreferenceIssue> {
    let mut node = settings?;
    for part in key.split('.') {
        if node.is_null() {
            return None;
        }
        if !node.is_object() {
            return Some(PreferenceIssue::Parent);
        }
        node = node.get(part)?;
    }
    if node.is_null() {
        return None;
    }
    match default {
        "true" | "false" => (!node.is_boolean()).then_some(PreferenceIssue::Boolean),
        _ if default.parse::<u64>().is_ok() => {
            node.as_u64().is_none().then_some(PreferenceIssue::Integer)
        }
        _ => (!node.is_string()).then_some(PreferenceIssue::Text),
    }
}

// Only remove the requested override. Keep siblings, malformed parent
// values and explicit values that override a different inherited setting.
pub fn store_preference(
    settings: &mut Option<Value>,
    key: &str,
    value: Value,
    inherited: &Value,
) -> bool {
    if &value != inherited {
        return set_preference(settings, key, value);
    }
    fn remove(node: &mut Value, key: &str) {
        let Some(object) = node.as_object_mut() else {
            return;
        };
        if let Some((parent, rest)) = key.split_once('.') {
            if let Some(child) = object.get_mut(parent) {
                remove(child, rest);
                if child.as_object().is_some_and(|o| o.is_empty()) {
                    object.remove(parent);
                }
            }
        } else {
            object.remove(key);
        }
    }
    if let Some(root) = settings {
        if !root.is_object() {
            return false;
        }
        remove(root, key);
        if root.as_object().is_some_and(|o| o.is_empty()) {
            *settings = None;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn set_option(settings: &mut Option<Value>, key: &str, value: &str) -> bool {
        store_preference(settings, key, value.into(), &Value::Null)
    }

    #[test]
    fn invalid_server_values_do_not_look_like_accepted_presets() {
        use PreferenceIssue::*;
        let s = json!({"lint":{"enabled":"true"}, "completion":false, "formatterPrintWidth":105,
            "formatterIndentSize":-1, "exportPdf":true});
        assert_eq!(
            preference_issue(Some(&s), "lint.enabled", "false"),
            Some(Boolean)
        );
        assert_eq!(
            preference_issue(Some(&s), "completion.postfix", "true"),
            Some(Parent)
        );
        assert_eq!(
            preference_issue(Some(&s), "formatterPrintWidth", "120"),
            None
        );
        assert_eq!(
            preference_issue(Some(&s), "formatterIndentSize", "2"),
            Some(Integer)
        );
        assert_eq!(preference_issue(Some(&s), "exportPdf", "never"), Some(Text));
        assert_eq!(preference_issue(Some(&s), "missing", "false"), None);
    }

    #[test]
    fn only_user_overrides_are_stored() {
        let mut s = Some(json!({"lint":{"enabled":true,"when":"onType"},"fontPaths":["fonts"]}));
        assert!(store_preference(
            &mut s,
            "lint.enabled",
            json!(false),
            &json!(false)
        ));
        assert_eq!(
            s,
            Some(json!({"lint":{"when":"onType"},"fontPaths":["fonts"]}))
        );
        assert!(store_preference(
            &mut s,
            "lint.when",
            json!("onSave"),
            &json!("onSave")
        ));
        assert_eq!(s, Some(json!({"fontPaths":["fonts"]})));
        let mut s = None;
        assert!(store_preference(
            &mut s,
            "exportPdf",
            json!("never"),
            &json!("onSave")
        ));
        assert_eq!(s, Some(json!({"exportPdf":"never"})));
        assert!(store_preference(
            &mut s,
            "exportPdf",
            json!("onSave"),
            &json!("onSave")
        ));
        assert!(s.is_none());
    }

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
