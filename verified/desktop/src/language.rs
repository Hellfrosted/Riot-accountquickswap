use std::{collections::HashMap, sync::OnceLock};

pub const LANGUAGES: [(&str, &str); 6] = [
    ("en_US", "English (US)"),
    ("pt_BR", "Português (Brasil)"),
    ("zh_CN", "中文 (简体)"),
    ("es_ES", "Español (España)"),
    ("ko_KR", "한국어"),
    ("vi_VN", "Tiếng Việt"),
];

type Catalogs = HashMap<&'static str, HashMap<String, String>>;

pub fn translations(locale: &str) -> Option<&'static HashMap<String, String>> {
    static CATALOGS: OnceLock<Catalogs> = OnceLock::new();
    if locale == "en_US" {
        return None;
    }
    CATALOGS
        .get_or_init(|| {
            [
                ("pt_BR", include_str!("../../../localization/pt_BR.po")),
                ("zh_CN", include_str!("../../../localization/zh_CN.po")),
                ("es_ES", include_str!("../../../localization/es_ES.po")),
                ("ko_KR", include_str!("../../../localization/ko_KR.po")),
                ("vi_VN", include_str!("../../../localization/vi_VN.po")),
            ]
            .into_iter()
            .map(|(code, source)| (code, parse(source)))
            .collect()
        })
        .get(locale)
}

fn parse(source: &str) -> HashMap<String, String> {
    let mut catalog = HashMap::new();
    let mut key = String::new();
    let mut text = String::new();
    let mut in_translation = false;
    for line in source.lines().chain(["msgid \"\""]) {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("msgid ") {
            if !key.is_empty() && !text.is_empty() {
                catalog.insert(std::mem::take(&mut key), std::mem::take(&mut text));
            }
            key = serde_json::from_str(value).unwrap_or_default();
            text.clear();
            in_translation = false;
        } else if let Some(value) = line.strip_prefix("msgstr ") {
            text = serde_json::from_str(value).unwrap_or_default();
            in_translation = true;
        } else if line.starts_with('"')
            && let Ok(value) = serde_json::from_str::<String>(line)
        {
            if in_translation {
                text.push_str(&value);
            } else {
                key.push_str(&value);
            }
        }
    }
    catalog
}
