#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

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
fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None => launcher::run().map_err(|e| e.to_string()),
        Some("--list-backends") => {
            for (api, result) in native::detect() {
                match result {
                    Ok(()) => println!("{}", api.argument()),
                    Err(e) => eprintln!("{}: {e}", api.label()),
                }
            }
            Ok(())
        }
        Some(mode @ ("--render" | "--smoke-test")) => {
            let api = args
                .get(1)
                .and_then(|s| Backend::from_argument(s))
                .ok_or_else(|| {
                    format!(
                        "Expected a render backend: {}",
                        Backend::ALL.map(Backend::argument).join(", ")
                    )
                })?;
            if mode == "--smoke-test" {
                let mesh = scene::sample_mesh().map_err(|e| e.to_string())?;
                return native::probe(api, Some(&mesh))
                    .map_err(|e| format!("{}: {e}", api.label()));
            }
            let number = |name: &str, default: u32| -> Result<u32, String> {
                let Some(i) = args.iter().position(|s| s == name) else {
                    return Ok(default);
                };
                args.get(i + 1)
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| format!("Invalid value for {name}"))
            };
            renderer::run_render_window(
                api,
                number("--width", 1024)?.clamp(400, 7680),
                number("--height", 576)?.clamp(300, 4320),
                number("--vsync", 1)? != 0,
            )
            .map_err(|e| format!("{}: {e}", api.label()))
        }
        Some(other) => Err(format!("Unknown option: {other}")),
    }
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            if args.is_empty() || args.first().is_some_and(|s| s == "--render") {
                launcher::show_error(&e);
            }
            std::process::ExitCode::FAILURE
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
