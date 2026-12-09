use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Language(usize);
struct PackInfo {
    id: u16,
    tag: &'static str,
    name: &'static str,
    font: &'static str,
    aliases: &'static [&'static str],
}

static ACTIVE: OnceLock<AtomicUsize> = OnceLock::new();

impl Language {
    pub(crate) fn all() -> impl ExactSizeIterator<Item = Self> {
        (0..PACKS.len()).map(Self)
    }
    pub(crate) fn index(self) -> usize {
        self.0
    }
    pub(crate) fn tag(self) -> &'static str {
        PACKS[self.0].tag
    }
    pub(crate) fn name(self) -> &'static str {
        PACKS[self.0].name
    }
    pub(crate) fn font(self) -> &'static str {
        PACKS[self.0].font
    }
    pub(crate) fn code(self) -> usize {
        usize::from(PACKS[self.0].id)
    }
    pub(crate) fn choices() -> String {
        std::iter::once("auto")
            .chain(Self::all().map(Self::tag))
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub(crate) fn parse(mut tag: &str) -> Option<Self> {
        if !tag
            .split('-')
            .all(|p| !p.is_empty() && p.len() <= 8 && p.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return None;
        }
        // 优先精确匹配，再逐级回退，例如 zh-Hant-HK → zh-Hant → zh
        loop {
            if let Some(index) = PACKS.iter().position(|p| {
                p.tag.eq_ignore_ascii_case(tag)
                    || p.aliases.iter().any(|a| a.eq_ignore_ascii_case(tag))
            }) {
                return Some(Self(index));
            }
            tag = tag.rsplit_once('-')?.0;
        }
    }

    pub(crate) fn for_display_language(tag: &str) -> Self {
        Self::parse(tag).unwrap_or(FALLBACK)
    }

    #[cfg(windows)]
    pub(crate) fn system() -> Self {
        use windows::{
            Win32::Globalization::{
                GetUserDefaultUILanguage, GetUserPreferredUILanguages, LCIDToLocaleName,
                MUI_LANGUAGE_NAME,
            },
            core::PWSTR,
        };
        let (mut count, mut len) = (0, 0);
        unsafe {
            if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len).is_ok()
                && len > 1
            {
                let mut buffer = vec![0u16; len as usize];
                if GetUserPreferredUILanguages(
                    MUI_LANGUAGE_NAME,
                    &mut count,
                    Some(PWSTR(buffer.as_mut_ptr())),
                    &mut len,
                )
                .is_ok()
                    && let Some(first) = buffer.split(|&c| c == 0).next().filter(|s| !s.is_empty())
                    && let Ok(tag) = String::from_utf16(first)
                {
                    return Self::for_display_language(&tag);
                }
            }
            let mut name = [0u16; 85];
            let n = LCIDToLocaleName(u32::from(GetUserDefaultUILanguage()), Some(&mut name), 0);
            if n > 1 {
                return Self::for_display_language(&String::from_utf16_lossy(
                    &name[..n as usize - 1],
                ));
            }
            FALLBACK
        }
    }

    #[cfg(not(windows))]
    pub(crate) fn system() -> Self {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        Self::for_display_language(
            &locale
                .split(['.', '@'])
                .next()
                .unwrap_or("")
                .replace('_', "-"),
        )
    }

    pub(crate) fn from_code(code: usize) -> Option<Self> {
        Self::all().find(|lang| lang.code() == code)
    }

    pub(crate) fn current() -> Self {
        Self(
            ACTIVE
                .get_or_init(|| AtomicUsize::new(Self::system().0))
                .load(Ordering::Relaxed),
        )
    }

    pub(crate) fn activate(self) {
        ACTIVE
            .get_or_init(|| AtomicUsize::new(self.0))
            .store(self.0, Ordering::Relaxed);
    }
}

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

#[cfg(test)]
mod tests {
    use super::Language;

    #[test]
    fn chinese_display_languages_respect_script_and_region() {
        for (expected, tags) in [
            (
                "zh-CN",
                &[
                    "zh",
                    "zh-CN",
                    "zh-SG",
                    "zh-Hans",
                    "zh-Hans-TW",
                    "zh-Hans-HK",
                    "zh-CHS",
                    "cmn-Hans",
                    "yue-Hans-HK",
                ][..],
            ),
            (
                "zh-TW",
                &[
                    "zh-TW",
                    "zh-HK",
                    "zh-MO",
                    "zh-Hant",
                    "zh-Hant-HK",
                    "zh-Hant-SG",
                    "ZH-hAnt-cN",
                    "zh-CHT",
                    "cmn-TW",
                    "cmn-Hant-CN",
                    "yue-HK",
                ][..],
            ),
            ("en-US", &["en-HK", "en-SG"][..]),
        ] {
            for &tag in tags {
                assert_eq!(Language::for_display_language(tag).tag(), expected, "{tag}");
            }
        }
    }

    #[test]
    fn only_automatic_selection_falls_back_for_unrecognized_tags() {
        for tag in ["zz-ZZ", "", "zh--TW", "not@locale"] {
            assert_eq!(Language::parse(tag), None, "{tag}");
            assert_eq!(
                Language::for_display_language(tag),
                super::FALLBACK,
                "{tag}"
            );
        }
    }

    #[test]
    fn registered_languages_round_trip_by_tag_and_window_message_id() {
        for lang in Language::all() {
            assert_eq!(Language::parse(lang.tag()), Some(lang));
            assert_eq!(Language::from_code(lang.code()), Some(lang));
        }
    }
}
