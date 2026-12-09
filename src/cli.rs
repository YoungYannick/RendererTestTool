use crate::{
    Backend,
    i18n::{Language, text},
};

pub(super) const VERSION: &str = env!("RENDERER_TOOL_VERSION");
const DEFAULT_WIDTH: u32 = 1024;
const DEFAULT_HEIGHT: u32 = 576;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Launcher,
    Help,
    Version,
    List,
    Smoke(Backend),
    Render {
        backend: Backend,
        width: u32,
        height: u32,
        vsync: bool,
    },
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
    let Some((mode, rest)) = args.split_first() else {
        return Ok(Command::Launcher);
    };
    match *mode {
        "--help" | "-h" => no_extra(lang, mode, rest).map(|()| Command::Help),
        "--version" | "--v" | "-V" | "-v" => no_extra(lang, mode, rest).map(|()| Command::Version),
        "--list-backends" | "--render" | "--smoke-test" if matches!(rest, [s] if is_help(s)) => {
            Ok(Command::Help)
        }
        "--list-backends" => no_extra(lang, mode, rest).map(|()| Command::List),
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
            if *mode == "--smoke-test" {
                return no_extra(lang, mode, options).map(|()| Command::Smoke(backend));
            }
            let (mut width, mut height, mut vsync) = (None, None, None);
            let mut args = options.iter().copied();
            while let Some(arg) = args.next() {
                let (name, inline) = arg
                    .split_once('=')
                    .map_or((arg, None), |(k, v)| (k, Some(v)));
                let (slot, min, max) = match name {
                    "--width" => (&mut width, 400, 7680),
                    "--height" => (&mut height, 300, 4320),
                    "--vsync" => (&mut vsync, 0, 1),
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
                backend,
                width: width.unwrap_or(DEFAULT_WIDTH),
                height: height.unwrap_or(DEFAULT_HEIGHT),
                vsync: vsync.unwrap_or(0) != 0,
            })
        }
        other => Err(text!(lang, cli.unknown, cmd = other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_keeps_defaults_and_accepts_explicit_options() {
        let parse_args = |args: &[&str]| parse_command(Language::current(), args);
        assert_eq!(parse_args(&[]), Ok(Command::Launcher));
        assert_eq!(
            parse_args(&["--render", "d3d11"]),
            Ok(Command::Render {
                backend: Backend::D3d11,
                width: 1024,
                height: 576,
                vsync: false
            })
        );
        assert_eq!(
            parse_args(&[
                "--render",
                "GL",
                "--vsync=1",
                "--height",
                "720",
                "--width=1280"
            ]),
            Ok(Command::Render {
                backend: Backend::OpenGl,
                width: 1280,
                height: 720,
                vsync: true
            })
        );
    }
}
