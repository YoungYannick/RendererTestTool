#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod renderer;

use std::env;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Visuals};
use eframe::{App, CreationContext, NativeOptions};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    DirectX12,
    OpenGl,
    Vulkan,
}

impl Backend {
    const ALL: [Self; 3] = [Self::DirectX12, Self::Vulkan, Self::OpenGl];

    fn label(self) -> &'static str {
        match self {
            Self::DirectX12 => "DirectX 12 (D3D12)",
            Self::OpenGl => "OpenGL",
            Self::Vulkan => "Vulkan",
        }
    }

    fn argument(self) -> &'static str {
        match self {
            Self::DirectX12 => "d3d12",
            Self::OpenGl => "opengl",
            Self::Vulkan => "vulkan",
        }
    }

    fn from_argument(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "d3d12" => Some(Self::DirectX12),
            "opengl" | "gl" => Some(Self::OpenGl),
            "vulkan" => Some(Self::Vulkan),
            _ => None,
        }
    }

    fn backends_flag(self) -> wgpu::Backends {
        match self {
            Self::DirectX12 => wgpu::Backends::DX12,
            Self::Vulkan => wgpu::Backends::VULKAN,
            Self::OpenGl => wgpu::Backends::GL,
        }
    }
}

struct RendererTestApp {
    backend: Backend,
    available_backends: Vec<Backend>,
    width: u32,
    height: u32,
    default_vsync: bool,
    always_on_top: bool,
    is_dark: bool,
    last_theme_check: Instant,
    status: String,
    status_is_error: bool,
}

impl RendererTestApp {
    fn new(cc: &CreationContext<'_>) -> Self {
        let is_dark = detect_system_dark_mode();
        apply_theme(&cc.egui_ctx, is_dark);

        let available_backends = detect_available_backends();
        let backend = available_backends[0];

        Self {
            backend,
            available_backends,
            width: 1024,
            height: 576,
            default_vsync: false,
            always_on_top: true,
            is_dark,
            last_theme_check: Instant::now(),
            status: String::new(),
            status_is_error: false,
        }
    }

    fn launch_render_window(&mut self) {
        let executable = match env::current_exe() {
            Ok(path) => path,
            Err(error) => {
                self.status = format!("Cannot locate executable: {error}");
                self.status_is_error = true;
                return;
            }
        };

        let mut command = Command::new(executable);
        command
            .arg("--render")
            .arg(self.backend.argument())
            .arg("--width")
            .arg(self.width.to_string())
            .arg("--height")
            .arg(self.height.to_string())
            .arg("--vsync")
            .arg(if self.default_vsync { "1" } else { "0" });

        // Release 使用 Windows GUI 子系统；Debug 也不额外弹出控制台窗口
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }

        match command.spawn() {
            Ok(_) => {
                self.status = "Render window launched".to_owned();
                self.status_is_error = false;
            }
            Err(error) => {
                self.status = format!("Launch failed: {error}");
                self.status_is_error = true;
            }
        }
    }
}

impl App for RendererTestApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if self.last_theme_check.elapsed() >= Duration::from_secs(1) {
            let new_mode = detect_system_dark_mode();
            if new_mode != self.is_dark {
                self.is_dark = new_mode;
                apply_theme(&ctx, self.is_dark);
            }
            self.last_theme_check = Instant::now();
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 32.0;
            ui.add_space(4.0);

            let available = self.available_backends.clone();
            egui::ComboBox::from_id_salt("backend_combo")
                .selected_text(self.backend.label())
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for backend in &available {
                        ui.selectable_value(&mut self.backend, *backend, backend.label());
                    }
                });

            ui.add_space(10.0);

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let field_width = (ui.available_width() - 24.0) / 2.0;
                ui.add_sized(
                    [field_width, 32.0],
                    egui::DragValue::new(&mut self.width)
                        .range(400..=7680)
                        .speed(1)
                        .min_decimals(0)
                        .max_decimals(0),
                );
                ui.add_sized([24.0, 32.0], egui::Label::new("×"));
                ui.add_sized(
                    [field_width, 32.0],
                    egui::DragValue::new(&mut self.height)
                        .range(300..=4320)
                        .speed(1)
                        .min_decimals(0)
                        .max_decimals(0),
                );
            });

            ui.add_space(4.0);

            let control_height = ui.spacing().interact_size.y;
            ui.spacing_mut().interact_size.y = 18.0;
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.default_vsync, "Enable V-Sync");
                ui.add_space(16.0);
                if ui.checkbox(&mut self.always_on_top, "Always on top").changed() {
                    let level = if self.always_on_top {
                        egui::WindowLevel::AlwaysOnTop
                    } else {
                        egui::WindowLevel::Normal
                    };
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                }
            });
            ui.spacing_mut().interact_size.y = control_height;
            ui.add_space(8.0);

            let button = egui::Button::new(egui::RichText::new("Launch Render").size(14.0));
            if ui.add_sized([ui.available_width(), 32.0], button).clicked() {
                self.launch_render_window();
            }

            ui.add_space(4.0);
            if self.status.is_empty() {
                ui.label(egui::RichText::new(" ").size(11.0));
            } else {
                let color = if self.status_is_error {
                    Color32::from_rgb(220, 38, 38)
                } else {
                    ui.visuals().text_color()
                };
                ui.label(egui::RichText::new(&self.status).size(11.0).color(color));
            }
        });
    }
}

fn detect_available_backends() -> Vec<Backend> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::DX12 | wgpu::Backends::VULKAN | wgpu::Backends::GL;
    let instance = wgpu::Instance::new(descriptor);

    let mut available = Vec::new();
    for backend in Backend::ALL {
        if backend == Backend::OpenGl
            || !pollster::block_on(instance.enumerate_adapters(backend.backends_flag()))
                .is_empty()
        {
            available.push(backend);
        }
    }
    available
}

fn detect_system_dark_mode() -> bool {
    matches!(dark_light::detect(), Ok(dark_light::Mode::Dark))
}

fn apply_theme(ctx: &egui::Context, dark: bool) {
    ctx.set_visuals(if dark { Visuals::dark() } else { Visuals::light() });
}

fn show_error_dialog(title: &str, message: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

        let title: Vec<u16> = std::ffi::OsStr::new(title)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let message: Vec<u16> = std::ffi::OsStr::new(message)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // SAFETY: Both strings are NUL-terminated UTF-16 buffers and remain alive for the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }

    #[cfg(not(windows))]
    eprintln!("{title}: {message}");
}

fn parse_number_arg(args: &[String], name: &str, default: u32) -> Result<u32, String> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(default);
    };
    let value = args
        .get(index + 1)
        .ok_or_else(|| format!("Argument {name} is missing a value"))?;
    value
        .parse::<u32>()
        .map_err(|_| format!("Argument {name} is not a valid positive integer: {value}"))
}

pub(crate) fn load_icon_rgba() -> (Vec<u8>, u32, u32) {
    let image = image::load_from_memory(include_bytes!("../assets/icon.ico"))
        .expect("Failed to read assets/icon.ico")
        .into_rgba8();

    let (width, height) = image.dimensions();

    (image.into_raw(), width, height)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();

    if args.first().is_some_and(|arg| arg == "--render") {
        let Some(api_arg) = args.get(1) else {
            show_error_dialog("Renderer Test Tool", "Missing render API argument");
            return ExitCode::FAILURE;
        };
        let Some(backend) = Backend::from_argument(api_arg) else {
            show_error_dialog("Renderer Test Tool", &format!("Unknown render API: {api_arg}"));
            return ExitCode::FAILURE;
        };

        let width = match parse_number_arg(&args, "--width", 1024) {
            Ok(value) => value.clamp(400, 7680),
            Err(error) => {
                show_error_dialog("Renderer Test Tool", &error);
                return ExitCode::FAILURE;
            }
        };
        let height = match parse_number_arg(&args, "--height", 576) {
            Ok(value) => value.clamp(300, 4320),
            Err(error) => {
                show_error_dialog("Renderer Test Tool", &error);
                return ExitCode::FAILURE;
            }
        };

        let vsync = match parse_number_arg(&args, "--vsync", 1) {
            Ok(value) => value != 0,
            Err(error) => {
                show_error_dialog("Renderer Test Tool", &error);
                return ExitCode::FAILURE;
            }
        };

        if let Err(error) = renderer::run_render_window(backend, width, height, vsync) {
            show_error_dialog("Renderer startup failed", &error);
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let (rgba, width, height) = load_icon_rgba();

    let native_options = NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([340.0, 184.0])
            .with_min_inner_size([340.0, 184.0])
            .with_maximize_button(false)
            .with_always_on_top()
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba,
                width,
                height,
            })),
        centered: true,
        ..Default::default()
    };

    match eframe::run_native(
        "Renderer Test Tool",
        native_options,
        Box::new(|cc| Ok(Box::new(RendererTestApp::new(cc)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            show_error_dialog("Renderer Test Tool", &format!("Main window failed to start: {error}"));
            ExitCode::FAILURE
        }
    }
}
