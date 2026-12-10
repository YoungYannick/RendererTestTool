use crate::{
    Backend,
    i18n::{Language, text},
};

#[cfg(windows)]
pub(super) mod backend_list;

pub(super) const VERSION: &str = env!("RENDERER_TOOL_VERSION");
const DEFAULT_WIDTH: u32 = 1024;
const DEFAULT_HEIGHT: u32 = 576;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Launcher,
    Help,
    Version,
    Gpus,
    List(Option<GpuChoice>),
    Smoke(Backend, GpuChoice, SmokeProfile),
    Render {
        backend: Backend,
        width: u32,
        height: u32,
        vsync: bool,
        antialias: bool,
        gpu: GpuChoice,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmokeProfile {
    Basic,
    Core33,
    Core46,
    DynamicRendering,
}
impl SmokeProfile {
    pub(crate) fn argument(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Core33 => "core-3.3",
            Self::Core46 => "core-4.6",
            Self::DynamicRendering => "dynamic-rendering",
        }
    }
    fn parse(lang: Language, backend: Backend, options: &[&str]) -> Result<Self, String> {
        let profiles: &[Self] = match backend {
            Backend::OpenGl => &[Self::Basic, Self::Core33, Self::Core46],
            Backend::Vulkan => &[Self::Basic, Self::DynamicRendering],
            _ => &[Self::Basic],
        };
        let mut profile = None;
        let mut args = options.iter().copied().peekable();
        while let Some(arg) = args.next() {
            let value = if arg == "--profile" {
                args.next_if(|v| !v.starts_with('-'))
            } else if let Some(value) = arg.strip_prefix("--profile=") {
                Some(value)
            } else {
                return Err(text!(lang, cli.extra, mode = "--smoke-test", arg = arg));
            };
            if profile.is_some() {
                return Err(text!(lang, cli.duplicate, name = "--profile"));
            }
            profile = Some(
                profiles
                    .iter()
                    .copied()
                    .find(|p| Some(p.argument()) == value)
                    .ok_or_else(|| {
                        text!(
                            lang,
                            cli.profile_invalid,
                            value = value.unwrap_or(""),
                            backend = backend.argument(),
                            choices = profiles
                                .iter()
                                .map(|p| p.argument())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })?,
            );
        }
        Ok(profile.unwrap_or(Self::Basic))
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum GpuChoice {
    #[default]
    Auto,
    Index(usize),
    Luid(u64),
}
impl GpuChoice {
    #[cfg(windows)]
    pub fn resolve(self) -> crate::native::Result<Option<crate::native::Adapter>> {
        if self == Self::Auto {
            return Ok(None);
        }
        let all = crate::native::adapters()?;
        let which = match self {
            Self::Index(i) => all.get(i),
            Self::Luid(id) => all.iter().find(|a| a.id == id),
            Self::Auto => unreachable!(),
        };
        which
            .cloned()
            .map(Some)
            .ok_or_else(|| text!(error.gpu_missing).into())
    }
    fn parse(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("auto") {
            Some(Self::Auto)
        } else if let Some(hex) = s.strip_prefix("luid:") {
            (hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| u64::from_str_radix(hex, 16).ok())
                .flatten()
                .map(Self::Luid)
        } else if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse().ok().map(Self::Index)
        } else {
            None
        }
    }
}

fn backends() -> String {
    Backend::ALL.map(Backend::argument).join(", ")
}

pub(super) fn help() -> String {
    text!(
        cli.help,
        version = VERSION,
        languages = Language::choices(),
        backends = backends(),
        width = DEFAULT_WIDTH,
        height = DEFAULT_HEIGHT
    )
}

fn is_help(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

fn no_extra(lang: Language, mode: &str, args: &[&str]) -> Result<(), String> {
    match args.first() {
        None => Ok(()),
        Some(arg) => Err(text!(lang, cli.extra, mode = mode, arg = arg)),
    }
}

pub(super) fn parse(args: &[String]) -> (Language, Result<Command, String>) {
    parse_with_default(args, Language::system())
}

fn parse_with_default(args: &[String], default: Language) -> (Language, Result<Command, String>) {
    let mut chosen = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut words = args.iter().map(String::as_str).peekable();
    while let Some(word) = words.next() {
        let value = if word == "--lang" {
            words.next_if(|s| !s.starts_with('-'))
        } else if let Some(value) = word.strip_prefix("--lang=") {
            Some(value)
        } else {
            rest.push(word);
            continue;
        };
        let lang = chosen.unwrap_or(default);
        if chosen.is_some() {
            return (lang, Err(text!(lang, cli.duplicate, name = "--lang")));
        }
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            return (
                lang,
                Err(text!(
                    lang,
                    cli.lang_missing,
                    languages = Language::choices()
                )),
            );
        };
        let parsed = if value.eq_ignore_ascii_case("auto") {
            default
        } else if let Some(lang) = Language::parse(value) {
            lang
        } else {
            return (
                lang,
                Err(text!(
                    lang,
                    cli.lang_invalid,
                    value = value,
                    languages = Language::choices()
                )),
            );
        };
        chosen = Some(parsed);
    }
    let lang = chosen.unwrap_or(default);
    (lang, parse_command(lang, &rest))
}

fn parse_command(lang: Language, args: &[&str]) -> Result<Command, String> {
    let mut selected = None;
    let mut filtered = Vec::new();
    let mut words = args.iter().copied().peekable();
    while let Some(word) = words.next() {
        let value = if word == "--gpu" {
            words.next_if(|s| !s.starts_with('-'))
        } else if let Some(v) = word.strip_prefix("--gpu=") {
            Some(v)
        } else {
            filtered.push(word);
            continue;
        };
        if selected.is_some() {
            return Err(text!(lang, cli.duplicate, name = "--gpu"));
        }
        selected = Some(value.and_then(GpuChoice::parse).ok_or_else(|| {
            text!(lang, cli.gpu_invalid, value = value.unwrap_or("")).to_string()
        })?);
    }
    let args = filtered.as_slice();
    if selected.is_some()
        && !args
            .first()
            .is_some_and(|s| matches!(*s, "--render" | "--smoke-test" | "--list-backends"))
    {
        return Err(text!(lang, cli.gpu_mode).into());
    }
    let gpu = selected.unwrap_or_default();
    let Some((mode, rest)) = args.split_first() else {
        return Ok(Command::Launcher);
    };
    match *mode {
        "--help" | "-h" => no_extra(lang, mode, rest).map(|()| Command::Help),
        "--version" | "--v" | "-V" | "-v" => no_extra(lang, mode, rest).map(|()| Command::Version),
        "--list-gpus" | "--list-backends" | "--render" | "--smoke-test" if matches!(rest, [s] if is_help(s)) => {
            Ok(Command::Help)
        }
        "--list-gpus" => no_extra(lang, mode, rest).map(|()| Command::Gpus),
        "--list-backends" => no_extra(lang, mode, rest).map(|()| Command::List(selected)),
        "--render" | "--smoke-test" => {
            let (name, options) = rest.split_first().ok_or_else(|| {
                text!(
                    lang,
                    cli.backend_missing,
                    mode = mode,
                    backends = backends()
                )
            })?;
            let backend = Backend::from_argument(name).ok_or_else(|| {
                text!(
                    lang,
                    cli.backend_invalid,
                    mode = mode,
                    name = name,
                    backends = backends()
                )
            })?;
            if matches!(options, [s] if is_help(s)) {
                return Ok(Command::Help);
            }
            if backend == Backend::Software && gpu != GpuChoice::Auto {
                return Err(text!(lang, error.software_gpu).into());
            }
            if *mode == "--smoke-test" {
                return Ok(Command::Smoke(
                    backend,
                    gpu,
                    SmokeProfile::parse(lang, backend, options)?,
                ));
            }
            let (mut width, mut height, mut vsync, mut aa) = (None, None, None, None);
            let mut args = options.iter().copied();
            while let Some(arg) = args.next() {
                let (name, inline) = arg
                    .split_once('=')
                    .map_or((arg, None), |(k, v)| (k, Some(v)));
                let (slot, min, max) = match name {
                    "--width" => (&mut width, 400, 7680),
                    "--height" => (&mut height, 300, 4320),
                    "--vsync" => (&mut vsync, 0, 1),
                    "--aa" => (&mut aa, 0, 1),
                    _ => return Err(text!(lang, cli.option_unknown, arg = arg)),
                };
                if slot.is_some() {
                    return Err(text!(lang, cli.duplicate, name = name));
                }
                let value = inline
                    .or_else(|| args.next())
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .ok_or_else(|| {
                        text!(lang, cli.value_missing, name = name, min = min, max = max)
                    })?;
                *slot = Some(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|v| (min..=max).contains(v))
                        .ok_or_else(|| {
                            text!(
                                lang,
                                cli.value_invalid,
                                name = name,
                                value = value,
                                min = min,
                                max = max
                            )
                        })?,
                );
            }
            Ok(Command::Render {
                gpu,
                backend,
                width: width.unwrap_or(DEFAULT_WIDTH),
                height: height.unwrap_or(DEFAULT_HEIGHT),
                vsync: vsync.unwrap_or(0) != 0,
                antialias: aa.unwrap_or(1) != 0,
            })
        }
        other => Err(text!(lang, cli.unknown, cmd = other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_profiles_keep_basic_as_default_and_preserve_the_selected_gpu() {
        let parse = |args: &[&str]| parse_command(Language::current(), args);
        for (backend, argument, profile) in [
            (Backend::OpenGl, "core-3.3", SmokeProfile::Core33),
            (Backend::OpenGl, "core-4.6", SmokeProfile::Core46),
            (
                Backend::Vulkan,
                "dynamic-rendering",
                SmokeProfile::DynamicRendering,
            ),
        ] {
            let api = backend.argument();
            assert_eq!(
                parse(&["--smoke-test", api]),
                Ok(Command::Smoke(
                    backend,
                    GpuChoice::Auto,
                    SmokeProfile::Basic
                ))
            );
            let expected = Ok(Command::Smoke(backend, GpuChoice::Index(1), profile));
            assert_eq!(
                parse(&["--gpu=1", "--smoke-test", api, "--profile", argument]),
                expected
            );
            assert_eq!(
                parse(&[
                    "--smoke-test",
                    api,
                    &format!("--profile={argument}"),
                    "--gpu",
                    "1"
                ]),
                expected
            );
        }
    }

    #[test]
    fn render_keeps_defaults_and_accepts_explicit_options() {
        let parse_args = |args: &[&str]| parse_command(Language::current(), args);
        assert_eq!(parse_args(&[]), Ok(Command::Launcher));
        assert_eq!(
            parse_args(&["--render", "d3d11"]),
            Ok(Command::Render {
                gpu: GpuChoice::Auto,
                backend: Backend::D3d11,
                width: 1024,
                height: 576,
                vsync: false,
                antialias: true,
            })
        );
        assert_eq!(
            parse_args(&[
                "--render",
                "GL",
                "--vsync=1",
                "--aa=0",
                "--height",
                "720",
                "--width=1280"
            ]),
            Ok(Command::Render {
                gpu: GpuChoice::Auto,
                backend: Backend::OpenGl,
                width: 1280,
                height: 720,
                vsync: true,
                antialias: false,
            })
        );
    }
}
