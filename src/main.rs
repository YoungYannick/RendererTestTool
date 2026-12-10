// 交互式终端根据可执行文件的子系统决定是否等待进程结束
#![cfg_attr(windows, windows_subsystem = "console")]

mod cli;
mod i18n;
use i18n::text;
#[cfg(windows)]
mod language_windows;
#[cfg(windows)]
mod launcher;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod placement;
#[cfg(all(windows, test))]
#[path = "../tests/support/preview.rs"]
mod preview;
#[cfg(windows)]
mod renderer;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod terminal;
#[cfg(windows)]
mod ui_font;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    D3d12,
    D3d11,
    D3d10,
    D3d9,
    OpenGl,
    Vulkan,
    Software,
}

impl Backend {
    const ALL: [Self; 7] = [
        Self::D3d12,
        Self::D3d11,
        Self::D3d10,
        Self::D3d9,
        Self::OpenGl,
        Self::Vulkan,
        Self::Software,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::D3d12 => "Direct3D 12",
            Self::D3d11 => "Direct3D 11",
            Self::D3d10 => "Direct3D 10",
            Self::D3d9 => "Direct3D 9",
            Self::OpenGl => "OpenGL",
            Self::Vulkan => "Vulkan",
            Self::Software => text!(backend.software),
        }
    }
    fn argument(self) -> &'static str {
        match self {
            Self::D3d12 => "d3d12",
            Self::D3d11 => "d3d11",
            Self::D3d10 => "d3d10",
            Self::D3d9 => "d3d9",
            Self::OpenGl => "opengl",
            Self::Vulkan => "vulkan",
            Self::Software => "software",
        }
    }
    fn from_argument(s: &str) -> Option<Self> {
        if s.eq_ignore_ascii_case("gl") {
            return Some(Self::OpenGl);
        }
        Self::ALL
            .into_iter()
            .find(|b| b.argument().eq_ignore_ascii_case(s))
    }
}

#[cfg(windows)]
fn load_icon_rgba() -> (Vec<u8>, u32, u32) {
    let image = image::load_from_memory(include_bytes!("../assets/icons/icon.ico"))
        .expect(text!(error.icon))
        .into_rgba8();
    let (w, h) = image.dimensions();
    (image.into_raw(), w, h)
}

#[cfg(windows)]
fn run(command: cli::Command) -> native::Result<()> {
    use std::io::{self, Write};
    let mut out = io::stdout();
    match command {
        cli::Command::Launcher => {
            terminal::detach_private_console();
            return launcher::run();
        }
        cli::Command::Help => writeln!(out, "{}", cli::help())?,
        cli::Command::Version => writeln!(out, "RendererTestTool {}", cli::VERSION)?,
        cli::Command::Gpus => {
            for (i, a) in native::adapters()?.iter().enumerate() {
                writeln!(out, "{i}\t{}\t{}", a.token(), a.name)?;
            }
        }
        cli::Command::List(gpu) => cli::backend_list::print(gpu, &mut out)?,
        cli::Command::Smoke(api, gpu, profile) => {
            let id = if profile == cli::SmokeProfile::Basic {
                api.argument().to_owned()
            } else {
                format!("{} [{}]", api.argument(), profile.argument())
            };
            let _ = writeln!(
                out,
                "{}",
                text!(cli.smoke_start, id = id, backend = api.label())
            );
            let _ = out.flush();
            let started = std::time::Instant::now();
            let actual = gpu
                .resolve()
                .and_then(|wanted| {
                    scene::sample_mesh()
                        .and_then(|mesh| native::smoke(api, wanted.as_ref(), profile, &mesh))
                })
                .map_err(|e| text!(cli.smoke_fail, id = id, error = e))?;
            if let Some(name) = actual.gpu {
                writeln!(out, "GPU: {name}")?;
            }
            if let Some(details) = actual.details {
                writeln!(out, "{details}")?;
            }
            writeln!(
                out,
                "{}",
                text!(cli.smoke_pass, id = id, ms = started.elapsed().as_millis())
            )?;
        }
        cli::Command::Render {
            backend,
            width,
            height,
            vsync,
            antialias,
            gpu,
        } => {
            let _ = writeln!(
                out,
                "{}",
                text!(
                    cli.render_start,
                    backend = backend.label(),
                    width = width,
                    height = height,
                    vsync = if vsync { text!(cli.on) } else { text!(cli.off) },
                    aa = if antialias {
                        text!(cli.on)
                    } else {
                        text!(cli.off)
                    }
                )
            );
            renderer::run_render_window(backend, width, height, vsync, antialias, gpu.resolve()?)
                .map_err(|e| text!(cli.render_failed, backend = backend.label(), error = e))?;
        }
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    use std::{
        io::{self, Write},
        process::ExitCode,
    };
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let (lang, parsed) = cli::parse(&args);
    lang.activate();
    let command = match parsed {
        Ok(command) => command,
        Err(e) => {
            let _ = writeln!(
                io::stderr(),
                "{}",
                text!(cli.usage_error, error = e, lang = lang.tag())
            );
            return ExitCode::from(2);
        }
    };
    #[cfg(windows)]
    let gui_error = matches!(command, cli::Command::Launcher)
        || (matches!(command, cli::Command::Render { .. })
            && std::env::var_os(launcher::GUI_RENDER_ENV).as_deref()
                == Some(std::ffi::OsStr::new("1")));
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(io::stderr(), "{e}");
            #[cfg(windows)]
            if gui_error {
                launcher::show_error(&e.to_string());
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn run(command: cli::Command) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{self, Write};
    match command {
        cli::Command::Help => writeln!(io::stdout(), "{}", cli::help())?,
        cli::Command::Version => writeln!(io::stdout(), "RendererTestTool {}", cli::VERSION)?,
        _ => return Err(text!(cli.windows_only).into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cli_names_are_unique_and_round_trip() {
        for api in Backend::ALL {
            assert_eq!(
                Backend::from_argument(&api.argument().to_uppercase()),
                Some(api)
            );
            assert!(!api.label().is_empty());
        }
        assert_eq!(Backend::from_argument("GL"), Some(Backend::OpenGl));
        assert_eq!(Backend::from_argument("d3d8"), None);
    }
}
