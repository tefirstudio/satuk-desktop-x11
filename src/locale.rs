use std::collections::BTreeMap;

use toml_edit::DocumentMut;

use satuk::locale as core_locale;

pub const EN_CATALOG: &str = include_str!("../locales/en.toml");
pub const TR_CATALOG: &str = include_str!("../locales/tr.toml");

#[derive(Clone)]
pub struct Catalog {
    core: core_locale::Catalog,
    entries: BTreeMap<String, String>,
    fallback: BTreeMap<String, String>,
}

impl Catalog {
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Catalog {
        let core = core_locale::Catalog::from_env(&get);
        let entries = parse_file(language_file(core.language()));
        let fallback = parse_file(EN_CATALOG);
        Catalog {
            core,
            entries,
            fallback,
        }
    }

    pub fn system() -> Catalog {
        Catalog::from_env(|name| std::env::var(name).ok())
    }

    pub fn language(&self) -> &str {
        self.core.language()
    }

    pub fn core(&self) -> &core_locale::Catalog {
        &self.core
    }

    pub fn text(&self, key: &str) -> String {
        self.entries
            .get(key)
            .or_else(|| self.fallback.get(key))
            .cloned()
            .unwrap_or_else(|| self.core.text(key))
    }

    pub fn format(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut text = self.text(key);
        for (name, value) in args {
            let pattern = format!("{{{name}}}");
            text = text.replace(&pattern, value);
        }
        text
    }
}

fn language_file(language: &str) -> &'static str {
    if language == core_locale::DEFAULT {
        EN_CATALOG
    } else if language == "tr" {
        TR_CATALOG
    } else {
        EN_CATALOG
    }
}

fn parse_file(text: &str) -> BTreeMap<String, String> {
    let mut entries = BTreeMap::new();
    if let Ok(document) = text.parse::<DocumentMut>() {
        for (key, item) in document.iter() {
            if let Some(value) = item.as_value().and_then(|value| value.as_str()) {
                entries.insert(key.to_string(), value.to_string());
            }
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::Catalog;
    use std::collections::BTreeMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn english_is_the_default() {
        let catalog = Catalog::from_env(env(&[]));
        assert_eq!(catalog.language(), "en");
        assert_eq!(
            catalog.format("wm.busy", &[("display", ":7")]),
            "Another window manager is running on :7."
        );
    }

    #[test]
    fn turkish_is_selected_from_the_environment() {
        let catalog = Catalog::from_env(env(&[("LC_ALL", "tr_TR.UTF-8")]));
        assert_eq!(catalog.language(), "tr");
        assert_eq!(
            catalog.format("wm.busy", &[("display", ":7")]),
            ":7 üzerinde başka bir pencere yöneticisi çalışıyor."
        );
    }

    #[test]
    fn language_order_follows_the_environment() {
        let catalog = Catalog::from_env(env(&[
            ("LC_MESSAGES", "tr_TR.UTF-8"),
            ("LANG", "en_US.UTF-8"),
        ]));
        assert_eq!(catalog.language(), "tr");
        let with_language =
            Catalog::from_env(env(&[("LC_ALL", "tr_TR.UTF-8"), ("LANGUAGE", "en:de")]));
        assert_eq!(with_language.language(), "en");
    }

    #[test]
    fn unknown_languages_fall_back_to_english() {
        let catalog = Catalog::from_env(env(&[("LANG", "de_DE.UTF-8")]));
        assert_eq!(catalog.language(), "en");
        assert!(catalog.text("shutdown.done").starts_with("Window manager"));
    }

    #[test]
    fn placeholders_are_replaced() {
        let catalog = Catalog::from_env(env(&[("LC_ALL", "tr_TR.UTF-8")]));
        let text = catalog.format("arg.missing", &[("option", "--config")]);
        assert_eq!(text, "--config seçeneği bir değer bekliyor.");
    }
}
