use fluent_bundle::{FluentArgs, FluentResource, concurrent::FluentBundle};
use std::{borrow::Cow, sync::OnceLock};

pub const LANGUAGES: [(&str, &str); 6] = [
    ("en_US", "English (US)"),
    ("pt_BR", "Português (Brasil)"),
    ("zh_CN", "中文 (简体)"),
    ("es_ES", "Español (España)"),
    ("ko_KR", "한국어"),
    ("vi_VN", "Tiếng Việt"),
];

const SOURCES: [(&str, &str); LANGUAGES.len()] = [
    ("en-US", include_str!("../localization/en_US.ftl")),
    ("pt-BR", include_str!("../localization/pt_BR.ftl")),
    ("zh-CN", include_str!("../localization/zh_CN.ftl")),
    ("es-ES", include_str!("../localization/es_ES.ftl")),
    ("ko-KR", include_str!("../localization/ko_KR.ftl")),
    ("vi-VN", include_str!("../localization/vi_VN.ftl")),
];

fn locale_index(locale: &str) -> usize {
    LANGUAGES
        .iter()
        .zip(SOURCES)
        .position(|((legacy, _), (tag, _))| {
            locale.eq_ignore_ascii_case(legacy) || locale.eq_ignore_ascii_case(tag)
        })
        .unwrap_or(0)
}

pub fn picker_locale(locale: &str) -> &'static str {
    LANGUAGES[locale_index(locale)].0
}

type Bundle = FluentBundle<FluentResource>;

#[derive(Clone, Copy)]
pub struct Localizer {
    selected: &'static Bundle,
}

fn bundle(index: usize) -> &'static Bundle {
    // Parse only the catalogs actually used (selected + English fallback on
    // a miss) instead of all six at first view.
    static BUNDLES: OnceLock<[OnceLock<Bundle>; LANGUAGES.len()]> = OnceLock::new();
    let bundles = BUNDLES.get_or_init(|| std::array::from_fn(|_| OnceLock::new()));
    bundles[index].get_or_init(|| {
        let (tag, source) = SOURCES[index];
        let resource = FluentResource::try_new(source.to_owned())
            .unwrap_or_else(|(_, errors)| panic!("Invalid Fluent catalog {tag}: {errors:?}"));
        let mut bundle = Bundle::new_concurrent(vec![tag.parse().expect("valid locale tag")]);
        bundle.add_resource(resource).expect("unique message IDs");
        bundle
    })
}

impl Localizer {
    pub fn new(locale: &str) -> Self {
        Self {
            selected: bundle(locale_index(locale)),
        }
    }

    pub fn text(self, id: &str) -> Cow<'static, str> {
        self.format(id, None)
    }

    pub fn format(self, id: &str, args: Option<&FluentArgs<'_>>) -> Cow<'static, str> {
        let resolve = |bundle: &'static Bundle| {
            let pattern = bundle.get_message(id)?.value()?;
            let mut errors = Vec::new();
            let output = bundle.format_pattern(pattern, args, &mut errors);
            (errors.is_empty() && !output.trim().is_empty()).then_some(output)
        };
        resolve(self.selected)
            .or_else(|| resolve(bundle(0)))
            .unwrap_or_else(|| Cow::Owned(id.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn shipped_catalogs_cover_english_and_format_successfully() {
        fn keys(source: &str) -> BTreeSet<&str> {
            source
                .lines()
                .filter_map(|line| {
                    let (id, _) = line.split_once(" =")?;
                    (!id.starts_with([' ', '#'])).then_some(id)
                })
                .collect()
        }
        let english = keys(SOURCES[0].1);
        let mut args = FluentArgs::new();
        for id in ["name", "tier", "version", "label", "value", "number"] {
            args.set(id, "テスト {literal}");
        }
        for id in ["count", "level"] {
            args.set(id, 2);
        }
        for ((locale, _), (_, source)) in LANGUAGES.into_iter().zip(SOURCES) {
            assert_eq!(keys(source), english, "{locale}");
            let localizer = Localizer::new(locale);
            for &id in &english {
                let bundle = localizer.selected;
                let value = bundle.get_message(id).unwrap().value().unwrap();
                let mut errors = Vec::new();
                assert!(
                    !bundle
                        .format_pattern(value, Some(&args), &mut errors)
                        .trim()
                        .is_empty()
                );
                assert!(errors.is_empty(), "{locale}/{id}: {errors:?}");
            }
        }
    }

    #[test]
    fn locales_are_independent_and_pluralization_uses_the_count() {
        let english = Localizer::new("unknown");
        let spanish = Localizer::new("es-ES");
        assert_eq!(english.text("settings"), "Settings");
        assert_ne!(english.text("settings"), spanish.text("settings"));
        let args = FluentArgs::from_iter([("count", 1)]);
        assert_eq!(
            english.format("backup-restored", Some(&args)),
            "Restored one account."
        );
        let args = FluentArgs::from_iter([("count", 2)]);
        let output = english.format("backup-restored", Some(&args));
        assert!(output.contains('2') && output.ends_with("accounts."));
        let args = FluentArgs::from_iter([("name", "{literal}")]);
        assert!(
            spanish
                .format("manage-account", Some(&args))
                .contains("{literal}")
        );
    }
}
