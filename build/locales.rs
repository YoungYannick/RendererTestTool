use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

struct Pack {
    id: u16,
    tag: String,
    name: String,
    font: String,
    aliases: Vec<String>,
    fallback: bool,
    entries: BTreeMap<String, String>,
}

fn load(path: &Path) -> Pack {
    let tag = path.file_stem().unwrap().to_str().unwrap().to_owned();
    let mut data: toml::value::Table =
        toml::from_str(&fs::read_to_string(path).unwrap()).expect(&tag);
    let meta = data.remove("language").expect("缺少 [language]");
    let id = meta["id"]
        .as_integer()
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&n| n != 0)
        .expect("语言编号必须是 1 到 65535 之间的整数");
    let name = meta["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .expect("缺少语言自称")
        .to_owned();
    let font = meta
        .get("font")
        .map(|v| {
            v.as_str()
                .filter(|s| !s.trim().is_empty())
                .expect("font 必须是字体名称")
        })
        .unwrap_or("Segoe UI")
        .to_owned();
    let aliases = meta
        .get("aliases")
        .map(|v| v.clone().try_into().expect("aliases 必须是字符串数组"))
        .unwrap_or_default();
    let fallback = meta
        .get("fallback")
        .is_some_and(|v| v.as_bool().expect("fallback 必须是布尔值"));
    let mut entries = BTreeMap::new();
    for (section, values) in data {
        for (key, value) in values.as_table().expect("词条必须按节组织") {
            let key = format!("{section}.{key}");
            let text = value
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| panic!("{tag}: {key} 必须是非空字符串"));
            entries.insert(key, text.to_owned());
        }
    }
    Pack {
        id,
        tag,
        name,
        font,
        aliases,
        fallback,
        entries,
    }
}

pub fn compile() {
    let dir = "assets/locales";
    println!("cargo:rerun-if-changed={dir}");
    let mut packs: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "toml"))
        .map(|p| load(&p))
        .collect();
    packs.sort_by_key(|p| p.id);
    let defaults: Vec<_> = packs
        .iter()
        .enumerate()
        .filter(|(_, p)| p.fallback)
        .collect();
    let [(fallback, base)] = defaults.as_slice() else {
        panic!("需要且只能指定一个兜底语言包")
    };
    let mut ids = BTreeSet::new();
    let mut tags = BTreeSet::from(["auto".to_owned()]);
    let mut code = format!(
        "const FALLBACK: Language = Language({fallback});\nconst PACKS: &[PackInfo] = &[\n"
    );
    for p in &packs {
        assert!(ids.insert(p.id), "重复的语言编号：{}", p.id);
        for tag in std::iter::once(&p.tag).chain(&p.aliases) {
            assert!(
                tag.split('-').all(|s| !s.is_empty()
                    && s.len() <= 8
                    && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                    && tags.insert(tag.to_ascii_lowercase()),
                "无效或重复的语言标记：{tag}"
            );
        }
        assert_eq!(
            base.entries.keys().collect::<Vec<_>>(),
            p.entries.keys().collect::<Vec<_>>(),
            "{} 的词条不完整或多余",
            p.tag
        );
        writeln!(
            code,
            "PackInfo {{ id: {}, tag: {:?}, name: {:?}, font: {:?}, aliases: &{:?} }},",
            p.id, p.tag, p.name, p.font, p.aliases
        )
        .unwrap();
    }
    code.push_str("];\nmacro_rules! text {\n");
    for key in base.entries.keys() {
        let formatted = packs.iter().any(|p| p.entries[key].contains('{'));
        let args = if formatted { ", $($args:tt)+" } else { "" };
        writeln!(
            code,
            "($lang:expr, {key}{args}) => {{ match ($lang).index() {{"
        )
        .unwrap();
        for (index, p) in packs.iter().enumerate() {
            let value = &p.entries[key];
            if formatted {
                writeln!(code, "{index} => format!({value:?}, $($args)+),").unwrap();
            } else {
                writeln!(code, "{index} => {value:?},").unwrap();
            }
        }
        code.push_str("_ => unreachable!(), } };\n");
    }
    code.push_str("($group:ident.$key:ident $(, $($args:tt)+)?) => { $crate::i18n::text!($crate::i18n::Language::current(), $group.$key $(, $($args)+)?) };\n}\npub(crate) use text;\n");
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("locales.rs"),
        code,
    )
    .unwrap();
}
