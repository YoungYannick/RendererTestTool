// Interactive shells use the executable's subsystem to decide whether to wait.
#![cfg_attr(windows, windows_subsystem = "console")]

#[cfg(any(windows, test))]
mod cli;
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

#[cfg(any(windows, test))]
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

#[cfg(any(windows, test))]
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
            Self::Software => "Software",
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
        .expect("Invalid embedded icon")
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
        cli::Command::List => {
            let mut found = false;
            for (api, result) in native::detect() {
                match result {
                    Ok(()) => {
                        writeln!(out, "{}", api.argument())?;
                        found = true;
                    }
                    Err(e) => {
                        let _ = writeln!(io::stderr(), "{}: {e}", api.label());
                    }
                }
            }
            if !found {
                return Err("没有检测到可用的图形后端".into());
            }
        }
        cli::Command::Smoke(api) => {
            let id = api.argument();
            let _ = writeln!(out, "正在测试 {id}（{}，隐藏窗口）…", api.label());
            let _ = out.flush();
            let started = std::time::Instant::now();
            scene::sample_mesh()
                .and_then(|mesh| native::probe(api, Some(&mesh)))
                .map_err(|e| format!("FAIL {id}: {e}"))?;
            writeln!(
                out,
                "PASS {id}：绘制、调整尺寸和切换垂直同步测试通过（{} ms）",
                started.elapsed().as_millis()
            )?;
        }
        cli::Command::Render {
            backend,
            width,
            height,
            vsync,
        } => {
            let _ = writeln!(
                out,
                "正在启动 {}：{width} × {height}，垂直同步{}",
                backend.label(),
                if vsync { "开启" } else { "关闭" }
            );
            renderer::run_render_window(backend, width, height, vsync)
                .map_err(|e| format!("{} 渲染失败：{e}", backend.label()))?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::{
        io::{self, Write},
        process::ExitCode,
    };
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let command = match cli::parse(&args) {
        Ok(command) => command,
        Err(e) => {
            let _ = writeln!(
                io::stderr(),
                "参数错误：{e}\n运行 RendererTestTool.exe --help 查看用法"
            );
            return ExitCode::from(2);
        }
    };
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
            if gui_error {
                launcher::show_error(&e.to_string());
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("Renderer Test Tool requires Windows.");
    std::process::ExitCode::FAILURE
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
