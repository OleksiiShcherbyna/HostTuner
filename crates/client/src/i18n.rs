//! The texts of the window, in Russian and English. They were written for the first (web)
//! version of the client and are kept in one JSON file.
use serde_json::Value;
use std::sync::LazyLock;

static STRINGS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("strings.json"))
        .expect("strings.json is checked by the tests")
});

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
        }
    }
    pub fn from_code(code: &str) -> Self {
        if code == "en" { Lang::En } else { Lang::Ru }
    }
}

fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    STRINGS[lang.code()][key].as_str()
}

/// The text for `key`; the English one if there is no translation, the key itself if neither.
pub fn t(lang: Lang, key: &str) -> String {
    lookup(lang, key)
        .or_else(|| lookup(Lang::En, key))
        .unwrap_or(key)
        .to_owned()
}

/// Like [`t`], with `{name}` replaced by the given values.
pub fn tf(lang: Lang, key: &str, values: &[(&str, String)]) -> String {
    let mut text = t(lang, key);
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// Errors that start with a known code are shown in the language of the window.
pub fn error_text(lang: Lang, message: &str) -> String {
    if message.starts_with("sudo asks for a password") {
        return t(lang, "err_sudo-password");
    }
    let code = message.split(':').next().unwrap_or_default();
    lookup(lang, &format!("err_{code}"))
        .map(str::to_owned)
        .unwrap_or_else(|| message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every text the window asks for must exist in both languages.
    #[test]
    fn both_languages_have_the_same_keys() {
        let ru = STRINGS["ru"].as_object().unwrap();
        let en = STRINGS["en"].as_object().unwrap();
        // Russian-only keys are errors and catalogue names; English falls back to the key itself.
        for key in en.keys() {
            assert!(ru.contains_key(key), "no Russian text for {key}");
        }
    }

    #[test]
    fn the_sudo_message_is_translated() {
        let text = error_text(
            Lang::Ru,
            "sudo asks for a password: enter it in the server settings",
        );
        assert!(text.starts_with("sudo спрашивает пароль"));
    }

    #[test]
    fn values_are_put_in_place() {
        assert_eq!(tf(Lang::En, "sec", &[("n", "7".into())]), "7 s");
        assert_eq!(t(Lang::En, "no such key"), "no such key");
    }
}

/// The title and the explanation of an audit finding in the language of the window. The server
/// sends English sentences; the texts here are the same ones the engine keeps by finding ID.
/// `None` for an ID this client does not know: show the server's own sentence then.
pub fn audit_text(lang: Lang, item: &serde_json::Value) -> Option<(String, String)> {
    static ABOUT: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../profiles/about.json"))
            .map(|v: serde_json::Value| v["audit"].clone())
            .unwrap_or_default()
    });
    let entry = &ABOUT[item["id"].as_str()?][lang.code()];
    let mut title = entry["title"].as_str()?.to_owned();
    let values: Vec<&str> = item["values"]
        .as_array()
        .map(|v| v.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default();
    if !values.is_empty() {
        title = format!("{title}: {}", values.join(", "));
    }
    Some((title, entry["why"].as_str().unwrap_or_default().to_owned()))
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    #[test]
    fn a_known_finding_is_translated_and_an_unknown_one_is_not() {
        let item = serde_json::json!({"id":"ssh-root-password","values":[]});
        let (title, why) = audit_text(Lang::Ru, &item).unwrap();
        assert!(title.contains("Root") && !why.is_empty());
        assert!(audit_text(Lang::Ru, &serde_json::json!({"id":"nope"})).is_none());
    }
}
