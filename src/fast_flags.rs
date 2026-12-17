//! Roblox engine settings, also known as fast flags.

use std::sync::Mutex;

use regex::Regex;

use crate::{
    locale::{t, tf},
    log,
    settings::{flag_text, FlagMap, FAST_FLAGS},
};

pub const MANUAL_FULLSCREEN: &str = "FFlagHandleAltEnterFullscreenManually";
pub const DISABLE_SCALING: &str = "DFFlagDisableDPIScale";
pub const MSAA: &str = "FIntDebugForceMSAASamples";
pub const TEXTURE_OVERRIDE: &str = "DFFlagTextureQualityOverrideEnabled";
pub const TEXTURE_LEVEL: &str = "DFIntTextureQualityOverride";

/// Flags that have their own option in the settings.
pub const PRESETS: [&str; 5] = [MANUAL_FULLSCREEN, DISABLE_SCALING, MSAA, TEXTURE_OVERRIDE, TEXTURE_LEVEL];

const PREFIXES: [&str; 9] =
    ["FFlag", "DFFlag", "SFFlag", "FInt", "DFInt", "FString", "DFString", "FLog", "DFLog"];

/// The flags as they are on disk, to tell whether there is something to save.
static ORIGINAL: Mutex<Option<FlagMap>> = Mutex::new(None);

pub fn load(alert: bool) {
    FAST_FLAGS.load(alert);

    // lets Alt+Enter switch to exclusive fullscreen
    if get(MANUAL_FULLSCREEN).as_deref() != Some("False") {
        set(MANUAL_FULLSCREEN, Some("False"));
    }
    // taken after the change above, which the user has no reason to know about
    *ORIGINAL.lock().unwrap() = Some(FAST_FLAGS.get());
}

pub fn save() {
    FAST_FLAGS.save();
    *ORIGINAL.lock().unwrap() = Some(FAST_FLAGS.get());
}

pub fn changed() -> bool {
    ORIGINAL.lock().unwrap().as_ref().is_some_and(|original| *original != FAST_FLAGS.get())
}

pub fn get(name: &str) -> Option<String> {
    FAST_FLAGS.get().0.get(name).cloned()
}

/// Passing `None` deletes the flag.
pub fn set(name: &str, value: Option<&str>) {
    const IDENT: &str = "FastFlags::Set";
    FAST_FLAGS.update(|flags| match value {
        Some(value) => {
            if flags.0.get(name).is_none_or(|old| old != value) {
                log!(IDENT, "Setting of '{name}' to '{value}' is pending");
                flags.0.insert(name.into(), value.into());
            }
        }
        None => {
            if flags.0.remove(name).is_some() {
                log!(IDENT, "Deletion of '{name}' is pending");
            }
        }
    });
}

/// Checks a flag typed by the user. The error is ready to be shown.
pub fn validate(name: &str, value: &str) -> Result<(), String> {
    let is = |prefixes: &[&str]| prefixes.iter().any(|p| name.starts_with(p));
    let fail = |key: &str| Err(tf(key, &[&name]));

    if name.ends_with("_PlaceFilter") || name.ends_with("_DataCenterFilter") {
        let pattern = if is(&["FFlag", "DFFlag"]) {
            r"(?i)^(?:true|false)(;\d+)+$"
        } else if is(&["FInt", "DFInt"]) {
            r"^(\d+)?(;\d+)+$"
        } else if is(&["FString", "DFString", "FLog", "DFLog"]) {
            r"^[^;]*(;\d+)+$"
        } else {
            return fail("Menu.FastFlagEditor.InvalidPlaceFilter");
        };
        if !Regex::new(pattern).unwrap().is_match(value) {
            return fail("Menu.FastFlagEditor.InvalidPlaceFilter");
        }
    } else if is(&["FInt", "DFInt"]) && value.trim().parse::<i32>().is_err() {
        return fail("Menu.FastFlagEditor.InvalidNumberValue");
    } else if is(&["FFlag", "DFFlag"]) && !["true", "false"].contains(&value.to_lowercase().as_str()) {
        return fail("Menu.FastFlagEditor.InvalidBoolValue");
    }

    if !is(&PREFIXES) {
        fail("Menu.FastFlagEditor.InvalidPrefix")
    } else if !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        fail("Menu.FastFlagEditor.InvalidCharacter")
    } else {
        Ok(())
    }
}

/// Parses pasted JSON, forgiving what people commonly leave out or add:
/// missing braces, comments and trailing commas.
pub fn parse_import(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut json = text.trim().to_string();
    if !json.starts_with('{') {
        json.insert(0, '{');
    }
    if !json.ends_with('}') {
        match json.rfind('}') {
            Some(end) => json.truncate(end + 1),
            None => json.push('}'),
        }
    }
    let values: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&strip_json_extras(&json)).map_err(|e| e.to_string())?;
    Ok(values.into_iter().filter_map(|(k, v)| Some((k, flag_text(&v)?))).collect())
}

/// Removes comments and trailing commas, leaving strings alone.
fn strip_json_extras(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    let mut chars = json.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.by_ref().find(|c| *c == '\n');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            '}' | ']' => {
                out.truncate(out.trim_end().len());
                if out.ends_with(',') {
                    out.pop();
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

type Choice = (&'static str, Option<&'static str>);

pub fn msaa_options() -> [Choice; 4] {
    [(t("Common.Automatic"), None), ("1x", Some("1")), ("2x", Some("2")), ("4x", Some("4"))]
}

pub fn texture_options() -> [Choice; 5] {
    [
        (t("Common.Automatic"), None),
        (t("Enums.FlagPresets.TextureQuality.Level0"), Some("0")),
        (t("Enums.FlagPresets.TextureQuality.Level1"), Some("1")),
        (t("Enums.FlagPresets.TextureQuality.Level2"), Some("2")),
        (t("Enums.FlagPresets.TextureQuality.Level3"), Some("3")),
    ]
}

pub fn set_texture_quality(level: Option<&str>) {
    set(TEXTURE_OVERRIDE, level.map(|_| "True"));
    set(TEXTURE_LEVEL, level);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_values_by_prefix() {
        assert!(validate("FFlagTest", "True").is_ok());
        assert!(validate("FFlagTest", "yes").is_err());
        assert!(validate("DFIntTest", "12").is_ok());
        assert!(validate("DFIntTest", "1.5").is_err());
        assert!(validate("FStringTest", "anything").is_ok());
        assert!(validate("Test", "1").is_err());
        assert!(validate("FFlagTe st", "true").is_err());
    }

    #[test]
    fn validates_place_filters() {
        assert!(validate("FFlagTest_PlaceFilter", "True;123;456").is_ok());
        assert!(validate("FFlagTest_PlaceFilter", "True").is_err());
        assert!(validate("FIntTest_PlaceFilter", "5;123").is_ok());
        assert!(validate("FStringTest_DataCenterFilter", "abc;1").is_ok());
    }

    #[test]
    fn import_repairs_common_mistakes() {
        let expected = vec![("FFlagA".to_string(), "True".to_string()), ("FIntB".into(), "2".into())];
        for text in [
            r#"{"FFlagA": true, "FIntB": 2}"#,
            r#""FFlagA": true, "FIntB": 2"#,
            r#"{"FFlagA": true, "FIntB": "2",}"#,
            "{\n// note\n\"FFlagA\": \"True\", /* x */ \"FIntB\": 2 } trailing",
        ] {
            assert_eq!(parse_import(text).unwrap(), expected, "{text}");
        }
        assert!(parse_import("not json").is_err());
        let url = parse_import(r#"{"FStringUrl": "https://a.b/c,}"}"#).unwrap();
        assert_eq!(url[0].1, "https://a.b/c,}");
    }
}
