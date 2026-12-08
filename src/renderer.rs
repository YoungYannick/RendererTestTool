use std::fs::{self, OpenOptions};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use font8x8::UnicodeFonts;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Icon, Window, WindowAttributes, WindowId};

#[cfg(windows)]
use winit::platform::windows::WindowAttributesExtWindows;

use crate::{Backend, load_icon_rgba};

const TOGGLE_X: f32 = 16.0;
const TOGGLE_Y: f32 = 16.0;
const TOGGLE_W: f32 = 150.0;
const TOGGLE_H: f32 = 22.0;

const WINDOW_BASE_X: i32 = 48;
const WINDOW_BASE_Y: i32 = 48;
const WINDOW_STEP: i32 = 32;

struct WindowSlot {
    seq: u64,
    pid: u32,
    x: i32,
    y: i32,
    moved: bool,
}

fn window_state_path() -> PathBuf {
    std::env::temp_dir().join("RendererTestTool_render_windows.state")
}

fn window_lock_path() -> PathBuf {
    std::env::temp_dir().join("RendererTestTool_render_windows.lock")
}

fn acquire_window_lock() -> Option<std::fs::File> {
    let path = window_lock_path();
    for _ in 0..600 {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Some(file),
            Err(ref error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(_) => return None,
        }
    }
    None
}

fn release_window_lock(lock: std::fs::File) {
    drop(lock);
    let _ = fs::remove_file(window_lock_path());
}

fn load_window_slots() -> Vec<WindowSlot> {
    let mut slots = Vec::new();
    if let Ok(content) = fs::read_to_string(window_state_path()) {
        for line in content.lines() {
            let parts: Vec<&str> = line.split('|').collect();
            if parts.len() != 5 {
                continue;
            }
            if let (Ok(seq), Ok(pid), Ok(x), Ok(y), Ok(moved)) = (
                parts[0].parse::<u64>(),
                parts[1].parse::<u32>(),
                parts[2].parse::<i32>(),
                parts[3].parse::<i32>(),
                parts[4].parse::<u8>(),
            ) {
                slots.push(WindowSlot {
                    seq,
                    pid,
                    x,
                    y,
                    moved: moved != 0,
                });
            }
        }
    }
    slots
}

fn save_window_slots(slots: &[WindowSlot]) {
    let mut content = String::new();
    for slot in slots {
        content.push_str(&format!(
            "{}|{}|{}|{}|{}\n",
            slot.seq,
            slot.pid,
            slot.x,
            slot.y,
            if slot.moved { 1 } else { 0 }
        ));
    }
    let _ = fs::write(window_state_path(), content);
}

fn register_window_position() -> (i32, i32) {
    let pid = std::process::id();
    let lock = acquire_window_lock();
    let mut slots = load_window_slots();
    slots.retain(|slot| slot.pid != pid);

    let occupied: Vec<(i32, i32)> = slots
        .iter()
        .filter(|slot| !slot.moved)
        .map(|slot| (slot.x, slot.y))
        .collect();

    let mut position = match slots.iter().max_by_key(|slot| slot.seq) {
        Some(last) if !last.moved => (last.x + WINDOW_STEP, last.y + WINDOW_STEP),
        _ => (WINDOW_BASE_X, WINDOW_BASE_Y),
    };
    while occupied
        .iter()
        .any(|slot| slot.0 == position.0 && slot.1 == position.1)
    {
        position = (position.0 + WINDOW_STEP, position.1 + WINDOW_STEP);
    }

    let seq = slots.iter().map(|slot| slot.seq).max().unwrap_or(0) + 1;
    slots.push(WindowSlot {
        seq,
        pid,
        x: position.0,
        y: position.1,
        moved: false,
    });
    save_window_slots(&slots);

    if let Some(lock) = lock {
        release_window_lock(lock);
    }

    position
}

fn mark_window_moved(pid: u32) {
    let lock = acquire_window_lock();
    let mut slots = load_window_slots();
    for slot in slots.iter_mut() {
        if slot.pid == pid {
            slot.moved = true;
        }
    }
    save_window_slots(&slots);
    if let Some(lock) = lock {
        release_window_lock(lock);
    }
}

fn unregister_window(pid: u32) {
    let lock = acquire_window_lock();
    let mut slots = load_window_slots();
    slots.retain(|slot| slot.pid != pid);
    save_window_slots(&slots);
    if let Some(lock) = lock {
        release_window_lock(lock);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 2],
    color: [f32; 4],
}

struct GpuState {
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    started_at: Instant,
    vsync: bool,
}

impl GpuState {
    async fn new(window: Arc<Window>, backend: Backend, vsync: bool) -> Result<Self, String> {
        let backends = match backend {
            Backend::DirectX12 => wgpu::Backends::DX12,
            Backend::OpenGl => wgpu::Backends::GL,
            Backend::Vulkan => wgpu::Backends::VULKAN,
        };

        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = backends;
        let instance = wgpu::Instance::new(descriptor);

        let surface = instance
            .create_surface(window.clone())
            .map_err(|error| format!("Failed to create render surface: {error}"))?;

        let adapter = pollster::block_on(
            instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                ..Default::default()
            }),
        )
        .map_err(|error| format!("No compatible GPU adapter found for the selected API: {error}"))?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("Renderer Test Device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|error| format!("Failed to create device: {error}"))?;

        let physical_size = window.inner_size();
        let width = physical_size.width.max(1);
        let height = physical_size.height.max(1);
        let capabilities = surface.get_capabilities(&adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| format.is_srgb())
            .or_else(|| capabilities.formats.first().copied())
            .ok_or_else(|| "The selected graphics API has no available surface format".to_owned())?;
        let alpha_mode = capabilities
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            present_mode: if vsync {
                wgpu::PresentMode::AutoVsync
            } else {
                wgpu::PresentMode::AutoNoVsync
            },
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Renderer Test Shader"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
struct VertexInput {
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    output.position = vec4<f32>(input.position, 0.0, 1.0);
    output.color = input.color;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return input.color;
}
"#
                .into(),
            ),
        });

        const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBUTES,
        };
        let targets = [Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Renderer Test Pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(vertex_layout)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });

        let max_vertices = 16384_u64;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Renderer Test Vertices"),
            size: max_vertices * std::mem::size_of::<Vertex>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            _instance: instance,
            surface,
            device,
            queue,
            config,
            pipeline,
            vertex_buffer,
            started_at: Instant::now(),
            vsync,
        })
    }

    fn resize(&mut self, new_size: PhysicalSize<u32>) {
        if new_size.width == 0 || new_size.height == 0 {
            return;
        }
        self.config.width = new_size.width;
        self.config.height = new_size.height;
        self.surface.configure(&self.device, &self.config);
    }

    fn set_vsync(&mut self, vsync: bool) {
        self.vsync = vsync;
        self.config.present_mode = if vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        self.surface.configure(&self.device, &self.config);
    }

    fn render(&mut self, window: &Window, fps: f32) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Validation => return,
        };

        let logical_size = window.inner_size().to_logical::<f32>(window.scale_factor());
        let vertices = make_vertices(
            logical_size.width.max(1.0),
            logical_size.height.max(1.0),
            self.started_at.elapsed().as_secs_f32() * std::f32::consts::TAU,
            self.vsync,
            fps,
        );

        if vertices.len() > 16384 {
            return;
        }

        self.queue
            .write_buffer(&self.vertex_buffer, 0, bytemuck::cast_slice(&vertices));

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Renderer Test Encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Renderer Test Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 17.0 / 255.0,
                            g: 17.0 / 255.0,
                            b: 17.0 / 255.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            pass.draw(0..vertices.len() as u32, 0..1);
        }

        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
    }
}

fn to_clip_position(x: f32, y: f32, width: f32, height: f32) -> [f32; 2] {
    let center_x = width * 0.5;
    let center_y = height * 0.5;
    [(x - center_x) / center_x, (center_y - y) / center_y]
}

fn add_rect(
    vertices: &mut Vec<Vertex>,
    x: f32,
    y: f32,
    rect_width: f32,
    rect_height: f32,
    canvas_width: f32,
    canvas_height: f32,
    angle: f32,
    color: [f32; 4],
) {
    let center_x = canvas_width * 0.5;
    let center_y = canvas_height * 0.5;
    let cos = angle.cos();
    let sin = angle.sin();
    let points = [
        [x, y],
        [x + rect_width, y],
        [x + rect_width, y + rect_height],
        [x, y + rect_height],
    ];
    let order = [0_usize, 1, 2, 0, 2, 3];

    for index in order {
        let [point_x, point_y] = points[index];
        let dx = point_x - center_x;
        let dy = center_y - point_y;
        let rotated_x = dx * cos - dy * sin;
        let rotated_y = dx * sin + dy * cos;
        let rotated_screen_x = center_x + rotated_x;
        let rotated_screen_y = center_y - rotated_y;
        vertices.push(Vertex {
            position: to_clip_position(
                rotated_screen_x,
                rotated_screen_y,
                canvas_width,
                canvas_height,
            ),
            color,
        });
    }
}

fn text_width(text: &str, scale: f32) -> f32 {
    text.chars().count() as f32 * 10.0 * scale - 2.0 * scale
}

fn push_text(
    vertices: &mut Vec<Vertex>,
    text: &str,
    x: f32,
    y: f32,
    scale: f32,
    color: [f32; 4],
    canvas_width: f32,
    canvas_height: f32,
) -> f32 {
    let advance = 10.0 * scale;
    let blank = [0_u8; 8];
    let mut cursor_x = x;

    for character in text.chars() {
        let glyph = font8x8::BASIC_FONTS.get(character).unwrap_or(blank);
        for (row, bits) in glyph.iter().enumerate() {
            for column in 0..8 {
                if *bits & (1_u8 << column) != 0 {
                    add_rect(
                        vertices,
                        cursor_x + column as f32 * scale,
                        y + row as f32 * scale,
                        scale,
                        scale,
                        canvas_width,
                        canvas_height,
                        0.0,
                        color,
                    );
                }
            }
        }
        cursor_x += advance;
    }

    text_width(text, scale)
}

fn make_vertices(width: f32, height: f32, angle: f32, vsync: bool, fps: f32) -> Vec<Vertex> {
    let mut vertices = Vec::with_capacity(16384);
    let white = [234.0 / 255.0, 234.0 / 255.0, 234.0 / 255.0, 1.0];
    let gray = [160.0 / 255.0, 160.0 / 255.0, 160.0 / 255.0, 1.0];

    draw_icosahedron(&mut vertices, width, height, angle);

    // 右上角显示当前窗口逻辑尺寸
    let size_text = format!("{} x {}", width.round() as u32, height.round() as u32);
    let size_scale = 2.0_f32;
    let size_w = text_width(&size_text, size_scale);
    push_text(
        &mut vertices,
        &size_text,
        width - 16.0 - size_w,
        16.0,
        size_scale,
        gray,
        width,
        height,
    );

    let cb_x = TOGGLE_X;
    let cb_y = TOGGLE_Y;
    let cb = 16.0_f32;
    let cb_border = 2.0_f32;
    add_rect(&mut vertices, cb_x, cb_y, cb, cb_border, width, height, 0.0, white);
    add_rect(
        &mut vertices,
        cb_x,
        cb_y + cb - cb_border,
        cb,
        cb_border,
        width,
        height,
        0.0,
        white,
    );
    add_rect(&mut vertices, cb_x, cb_y, cb_border, cb, width, height, 0.0, white);
    add_rect(
        &mut vertices,
        cb_x + cb - cb_border,
        cb_y,
        cb_border,
        cb,
        width,
        height,
        0.0,
        white,
    );
    if vsync {
        let inset = 4.0_f32;
        add_rect(
            &mut vertices,
            cb_x + inset,
            cb_y + inset,
            cb - inset * 2.0,
            cb - inset * 2.0,
            width,
            height,
            0.0,
            white,
        );
    }
    let label = if vsync { "VSync On" } else { "VSync Off" };
    push_text(&mut vertices, label, cb_x + cb + 8.0, cb_y, 2.0, gray, width, height);

    let fps_text = format!("FPS {}", fps.round() as u32);
    push_text(&mut vertices, &fps_text, cb_x, cb_y + cb + 8.0, 2.0, gray, width, height);

    vertices
}

fn draw_icosahedron(vertices: &mut Vec<Vertex>, width: f32, height: f32, angle: f32) {
    const PHI: f32 = 1.618_034;
    let radius = width.min(height) * 0.32;
    let cx = width * 0.5;
    let cy = height * 0.5;
    let focal = 3.0_f32;
    let tilt = 0.35_f32;

    let base: [[f32; 3]; 12] = [
        [-1.0, PHI, 0.0],
        [1.0, PHI, 0.0],
        [-1.0, -PHI, 0.0],
        [1.0, -PHI, 0.0],
        [0.0, -1.0, PHI],
        [0.0, 1.0, PHI],
        [0.0, -1.0, -PHI],
        [0.0, 1.0, -PHI],
        [PHI, 0.0, -1.0],
        [PHI, 0.0, 1.0],
        [-PHI, 0.0, -1.0],
        [-PHI, 0.0, 1.0],
    ];

    let norm = (1.0 + PHI * PHI).sqrt();
    let cos_a = angle.cos();
    let sin_a = angle.sin();
    let cos_t = tilt.cos();
    let sin_t = tilt.sin();

    let mut projected = [(0.0_f32, 0.0_f32, 0.0_f32); 12];
    for (i, v) in base.iter().enumerate() {
        let x = v[0] / norm;
        let y = v[1] / norm;
        let z = v[2] / norm;
        let x1 = x * cos_a + z * sin_a;
        let z1 = -x * sin_a + z * cos_a;
        let y2 = y * cos_t - z1 * sin_t;
        let z2 = y * sin_t + z1 * cos_t;
        let persp = focal / (focal - z2);
        projected[i] = (cx + x1 * radius * persp, cy - y2 * radius * persp, z2);
    }

    let mut min_edge = f32::MAX;
    for i in 0..12 {
        for j in (i + 1)..12 {
            let d = vec3_distance(&base, i, j);
            if d < min_edge {
                min_edge = d;
            }
        }
    }
    let threshold = min_edge * 1.05;

    for i in 0..12 {
        for j in (i + 1)..12 {
            if vec3_distance(&base, i, j) > threshold {
                continue;
            }
            let (x1, y1, z1) = projected[i];
            let (x2, y2, z2) = projected[j];
            let depth = ((z1 + z2) * 0.5 + 1.0) * 0.5;
            let shade = 0.30 + 0.70 * depth.clamp(0.0, 1.0);
            add_line(
                vertices,
                x1,
                y1,
                x2,
                y2,
                2.0,
                width,
                height,
                [shade, shade, shade, 1.0],
            );
        }
    }
}

fn vec3_distance(points: &[[f32; 3]; 12], i: usize, j: usize) -> f32 {
    let a = points[i];
    let b = points[j];
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn add_line(
    vertices: &mut Vec<Vertex>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    thickness: f32,
    canvas_width: f32,
    canvas_height: f32,
    color: [f32; 4],
) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let length = (dx * dx + dy * dy).sqrt().max(0.0001);
    let nx = -dy / length * (thickness * 0.5);
    let ny = dx / length * (thickness * 0.5);
    let corners = [
        [x1 + nx, y1 + ny],
        [x2 + nx, y2 + ny],
        [x2 - nx, y2 - ny],
        [x1 - nx, y1 - ny],
    ];
    let order = [0_usize, 1, 2, 0, 2, 3];
    for index in order {
        let [px, py] = corners[index];
        vertices.push(Vertex {
            position: to_clip_position(px, py, canvas_width, canvas_height),
            color,
        });
    }
}

fn toggle_rect_contains(x: f32, y: f32) -> bool {
    x >= TOGGLE_X && x <= TOGGLE_X + TOGGLE_W && y >= TOGGLE_Y && y <= TOGGLE_Y + TOGGLE_H
}

enum RenderCommand {
    Resize(u32, u32),
    SetVsync(bool),
    Exit,
}

struct RenderWindowApp {
    backend: Backend,
    width: u32,
    height: u32,
    window: Option<Arc<Window>>,
    error: Option<String>,
    vsync: bool,
    cursor: Option<(f32, f32)>,
    tx: Option<std::sync::mpsc::Sender<RenderCommand>>,
    handle: Option<std::thread::JoinHandle<()>>,
    pid: u32,
    assigned: (i32, i32),
    moved_reported: bool,
    started: Instant,
}

impl ApplicationHandler for RenderWindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let position = register_window_position();
        self.pid = std::process::id();
        self.assigned = position;
        self.started = Instant::now();

        let title = format!("3D Render Active - {}", self.backend.label());
        let (rgba, width, height) = load_icon_rgba();

        let icon = Icon::from_rgba(rgba, width, height).expect("Failed to create render window icon");

        #[allow(unused_mut)]
        let mut attributes: WindowAttributes = Window::default_attributes()
            .with_title(title)
            .with_window_icon(Some(icon))
            .with_inner_size(LogicalSize::new(self.width, self.height))
            .with_position(PhysicalPosition::new(position.0, position.1));

        #[cfg(windows)]
        {
            attributes = attributes.with_class_name("RendererTestRenderWindow");
        }

        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                unregister_window(self.pid);
                self.error = Some(format!("Failed to create render window: {error}"));
                event_loop.exit();
                return;
            }
        };

        let gpu = match pollster::block_on(GpuState::new(window.clone(), self.backend, self.vsync)) {
            Ok(gpu) => gpu,
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
                return;
            }
        };

        let (tx, rx) = std::sync::mpsc::channel();
        let render_window = window.clone();
        let handle = std::thread::spawn(move || render_loop(gpu, render_window, rx));

        self.tx = Some(tx);
        self.handle = Some(handle);
        self.window = Some(window);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        if window.id() != window_id {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                unregister_window(self.pid);
                if let Some(tx) = self.tx.as_ref() {
                    let _ = tx.send(RenderCommand::Exit);
                }
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(tx) = self.tx.as_ref() {
                    let _ = tx.send(RenderCommand::Resize(size.width, size.height));
                }
            }
            WindowEvent::Moved(position) => {
                if !self.moved_reported
                    && self.started.elapsed() >= std::time::Duration::from_millis(400)
                {
                    let dx = (position.x - self.assigned.0).abs();
                    let dy = (position.y - self.assigned.1).abs();
                    if dx > 2 || dy > 2 {
                        self.moved_reported = true;
                        mark_window_moved(self.pid);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let logical = position.to_logical::<f32>(window.scale_factor());
                self.cursor = Some((logical.x, logical.y));
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some((cx, cy)) = self.cursor {
                    if toggle_rect_contains(cx, cy) {
                        self.vsync = !self.vsync;
                        if let Some(tx) = self.tx.as_ref() {
                            let _ = tx.send(RenderCommand::SetVsync(self.vsync));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn render_loop(
    mut gpu: GpuState,
    window: Arc<Window>,
    rx: std::sync::mpsc::Receiver<RenderCommand>,
) {
    let mut frame_count = 0_u32;
    let mut fps = 0.0_f32;
    let mut fps_start = Instant::now();

    loop {
        loop {
            match rx.try_recv() {
                Ok(RenderCommand::Resize(w, h)) => gpu.resize(PhysicalSize::new(w, h)),
                Ok(RenderCommand::SetVsync(v)) => gpu.set_vsync(v),
                Ok(RenderCommand::Exit) => return,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        }

        gpu.render(&window, fps);

        frame_count += 1;
        let elapsed = fps_start.elapsed().as_secs_f32();
        if elapsed >= 0.5 {
            fps = frame_count as f32 / elapsed;
            frame_count = 0;
            fps_start = Instant::now();
        }
    }
}

pub fn run_render_window(
    backend: Backend,
    width: u32,
    height: u32,
    vsync: bool,
) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|error| format!("Failed to create event loop: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = RenderWindowApp {
        backend,
        width,
        height,
        window: None,
        error: None,
        vsync,
        cursor: None,
        tx: None,
        handle: None,
        pid: 0,
        assigned: (0, 0),
        moved_reported: false,
        started: Instant::now(),
    };

    event_loop
        .run_app(&mut app)
        .map_err(|error| format!("Render window event loop failed: {error}"))?;

    if let Some(tx) = app.tx.as_ref() {
        let _ = tx.send(RenderCommand::Exit);
    }
    if let Some(handle) = app.handle.take() {
        let _ = handle.join();
    }

    if app.pid != 0 {
        unregister_window(app.pid);
    }

    if let Some(error) = app.error {
        return Err(error);
    }

    Ok(())
}
