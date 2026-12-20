//! Translations. Keys missing from a language fall back to English.

use std::{
    collections::HashMap,
    fmt::Display,
    sync::RwLock,
};

use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};

include!(concat!(env!("OUT_DIR"), "/languages.rs"));

type Table = HashMap<String, String>;

/// Text that Corestrap does not have, because it is about this port.
const EXTRA: &[(&str, &str, &str)] = &[
    (
        "Ruststrap.Welcome",
        "Welcome to Ruststrap, a Rust port of Corestrap (formerly known as Bloxstrap).\n\nInstalling will make Ruststrap the program that opens Roblox links. Uninstalling it hands them back to the standard Roblox launcher.\n\nThis is an unofficial port: it is not made or supported by the Corestrap team.",
        "ยินดีต้อนรับสู่ Ruststrap ซึ่งเป็น Corestrap (ชื่อเดิม Bloxstrap) ที่พอร์ตมาเป็นภาษา Rust\n\nเมื่อติดตั้งแล้ว Ruststrap จะเป็นโปรแกรมที่ใช้เปิดลิงก์ Roblox ถ้าถอนการติดตั้ง ลิงก์จะกลับไปใช้ตัวเปิด Roblox ดั้งเดิม\n\nนี่เป็นพอร์ตที่ไม่เป็นทางการ ทีม Corestrap ไม่ได้เป็นผู้ทำหรือดูแล",
    ),
    (
        "Ruststrap.About",
        "Ruststrap is an unofficial Rust port of [Corestrap]({0}), formerly known as Bloxstrap. All credit for the original design and features goes to the people below.",
        "Ruststrap คือพอร์ตภาษา Rust ที่ไม่เป็นทางการของ [Corestrap]({0}) หรือชื่อเดิม Bloxstrap เครดิตของการออกแบบและฟีเจอร์ทั้งหมดเป็นของผู้ที่มีรายชื่อด้านล่าง",
    ),
    ("Ruststrap.CopyDetails", "Copy details", "คัดลอกรายละเอียด"),
    ("Ruststrap.Launch", "Launch", "เปิด"),
    ("Ruststrap.GameTitle", "Show the game's name in the title bar", "แสดงชื่อเกมบนแถบชื่อหน้าต่าง"),
    (
        "Ruststrap.GameTitle.Description",
        "While you're in a game, the Roblox window is named after it, in the taskbar too.",
        "เมื่อเข้าเกม คำว่า Roblox บนแถบชื่อหน้าต่างและทาสก์บาร์จะเปลี่ยนเป็นชื่อเกมนั้น",
    ),
    ("Ruststrap.Performance", "Performance mode", "โหมดลื่น"),
    ("Ruststrap.Performance.Off", "Off", "ปิด"),
    ("Ruststrap.Performance.Balanced", "Balanced", "สมดุล"),
    ("Ruststrap.Performance.Maximum", "Maximum", "ลื่นสุด"),
    (
        "Ruststrap.Performance.Off.Description",
        "Roblox runs with its own graphics settings, and yours below.",
        "ใช้กราฟิกตามที่ตั้งในเกม และตามตัวเลือกด้านล่าง",
    ),
    (
        "Ruststrap.Performance.Balanced.Description",
        "Simpler textures, no extra anti-aliasing and no grass, for less work and memory on the graphics card. The game goes before background programs.",
        "ลดความละเอียดพื้นผิว ปิดการลบรอยหยักเพิ่มเติมและหญ้า เพื่อลดงานและแรมที่การ์ดจอใช้ และให้เกมได้ใช้ CPU ก่อนโปรแกรมเบื้องหลัง",
    ),
    (
        "Ruststrap.Performance.Maximum.Description",
        "Also the lowest textures, short view distance, simple models, flat lighting and a gray sky. Games will look clearly worse, and the graphics quality in the game's menu has no effect.",
        "เพิ่มจากแบบสมดุล: พื้นผิวต่ำสุด มองเห็นใกล้ลง โมเดลหยาบ แสงเงาเรียบ และท้องฟ้าสีเทา ภาพจะแย่ลงชัดเจน และแถบคุณภาพกราฟิกในเกมจะไม่มีผล",
    ),
    (
        "Ruststrap.Performance.Controlled",
        "Set by performance mode.",
        "โหมดลื่นกำหนดค่านี้ให้อยู่",
    ),
    ("Ruststrap.Newsfeed", "Show Corestrap news in the launch menu", "แสดงข่าวของ Corestrap ในเมนูเริ่มต้น"),
];

/// What the user can pick from, in the order Corestrap lists them.
pub const SUPPORTED: &[(&str, &str)] = &[
    ("nil", ""),
    ("en", "English"),
    ("en-US", "English (United States)"),
    ("ar", "العربية"),
    ("bg", "Български"),
    ("cs", "Čeština"),
    ("de", "Deutsch"),
    ("da", "Dansk"),
    ("es-ES", "Español"),
    ("fa", "فارسی"),
    ("fi", "Suomi"),
    ("fil", "Filipino"),
    ("fr", "Français"),
    ("hi", "Hindi (Latin)"),
    ("hr", "Hrvatski"),
    ("id", "Bahasa Indonesia"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("lv", "Latviešu"),
    ("lt", "Lietuvių"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("pt-BR", "Português (Brasil)"),
    ("ro", "Română"),
    ("ru", "Русский"),
    ("sv-SE", "Svenska"),
    ("th", "ภาษาไทย"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
    ("zh-Hans-CN", "中文 (简体)"),
    ("zh-Hant-HK", "中文 (香港)"),
    ("zh-Hant-TW", "中文 (繁體)"),
];

struct Current {
    code: &'static str,
    /// Leaked, so that `t` can hand out plain `&'static str`s. This happens once
    /// per language change, which is at most a few times in the life of a process.
    table: Option<&'static Table>,
}

static CURRENT: RwLock<Current> = RwLock::new(Current { code: "en", table: None });

fn load(code: &str) -> Table {
    let mut table = Table::new();
    for (key, english, thai) in EXTRA {
        let text = if code == "th" { thai } else { english };
        table.insert(key.to_string(), text.to_string());
    }
    for name in ["en", code] {
        if let Some((_, json)) = LANGUAGES.iter().find(|(c, _)| *c == name) {
            table.extend(serde_json::from_str::<Table>(json).unwrap_or_default());
        }
    }
    table
}

/// Finds the closest translation for a Windows locale name such as `th-TH`.
fn closest(locale: &str) -> &'static str {
    let find = |wanted: &str| SUPPORTED.iter().map(|(c, _)| *c).find(|c| c.eq_ignore_ascii_case(wanted));
    let language = locale.split('-').next().unwrap_or("");
    if language == "zh" {
        return if locale.contains("HK") || locale.contains("MO") {
            "zh-Hant-HK"
        } else if locale.contains("TW") || locale.contains("Hant") {
            "zh-Hant-TW"
        } else {
            "zh-Hans-CN"
        };
    }
    find(locale)
        .or_else(|| find(language))
        .or_else(|| SUPPORTED.iter().map(|(c, _)| *c).find(|c| c.split('-').next() == Some(language)))
        .unwrap_or("en")
}

fn system_locale() -> String {
    let mut buffer = [0u16; 85];
    let len = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, Some(&mut buffer), 0) };
    String::from_utf16_lossy(&buffer[..(len.max(1) - 1) as usize])
}

pub fn is_supported(code: &str) -> bool {
    SUPPORTED.iter().any(|(c, _)| *c == code)
}

/// Switches language. `nil` means whatever Windows uses.
pub fn set(code: &str) {
    let code = match SUPPORTED.iter().find(|(c, _)| *c == code && *c != "nil") {
        Some((c, _)) => c,
        None => closest(&system_locale()),
    };
    let table: &'static Table = Box::leak(Box::new(load(code)));
    *CURRENT.write().unwrap() = Current { code, table: Some(table) };
}

pub fn current() -> &'static str {
    CURRENT.read().unwrap().code
}

/// The name to show for a language code.
pub fn name_of(code: &str) -> &'static str {
    match SUPPORTED.iter().find(|(c, _)| *c == code) {
        Some((c, name)) if *c != "nil" => name,
        _ => t("Common.SystemDefault"),
    }
}

/// Looks up a translated string.
pub fn t(key: &str) -> &'static str {
    let table = CURRENT.read().unwrap().table;
    let table = match table {
        Some(table) => table,
        None => {
            set("nil");
            CURRENT.read().unwrap().table.unwrap()
        }
    };
    match table.get(key) {
        Some(text) => text,
        None => {
            debug_assert!(false, "missing string {key}");
            Box::leak(key.to_string().into_boxed_str())
        }
    }
}

/// Same as [`t`], but `None` for an unknown key.
pub fn try_t(key: &str) -> Option<&'static str> {
    CURRENT.read().unwrap().table.and_then(|table| table.get(key)).map(|s| s.as_str())
}

/// Looks up a translated string and fills in `{0}`, `{1}` and so on.
pub fn tf(key: &str, args: &[&dyn Display]) -> String {
    let mut text = t(key).to_string();
    for (i, arg) in args.iter().enumerate() {
        text = text.replace(&format!("{{{i}}}"), &arg.to_string());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_parses_and_is_listed() {
        for (code, json) in LANGUAGES {
            let table: Table = serde_json::from_str(json).unwrap_or_else(|e| panic!("{code}: {e}"));
            assert!(!table.is_empty(), "{code} is empty");
            assert!(is_supported(code), "{code} cannot be selected");
        }
        for (code, _) in SUPPORTED.iter().filter(|(c, _)| *c != "nil") {
            assert!(LANGUAGES.iter().any(|(c, _)| c == code), "{code} has no file");
        }
    }

    #[test]
    fn windows_locales_map_to_translations() {
        assert_eq!(closest("th-TH"), "th");
        assert_eq!(closest("pt-PT"), "pt-BR");
        assert_eq!(closest("zh-CN"), "zh-Hans-CN");
        assert_eq!(closest("zh-TW"), "zh-Hant-TW");
        assert_eq!(closest("xx-YY"), "en");
        assert_eq!(closest("en-GB"), "en");
    }

    #[test]
    fn missing_keys_fall_back_to_english() {
        let thai = load("th");
        let english = load("en");
        assert!(english.keys().all(|key| thai.contains_key(key)));
        assert_eq!(thai["Menu.Title"], "ตั้งค่า Ruststrap");
    }
}
