use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use font8x8::UnicodeFonts;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Icon, Window, WindowAttributes, WindowId};

#[cfg(windows)]
use winit::platform::windows::WindowAttributesExtWindows;

use crate::{Backend, load_icon_rgba};

const SPEED_MIN: f32 = 0.0;
const SPEED_MAX: f32 = 100.0;
const PANEL_MARGIN: f32 = 16.0;
const PANEL_W: f32 = 258.0;
const PANEL_ROW_H: f32 = 26.0;
const PANEL_H: f32 = 160.0;
const PITCH_LIMIT: f32 = 1.4;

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

        let max_vertices = 160_000_u64;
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

    fn render(&mut self, window: &Window, fps: f32, rotation: Quat, flat_angle: f32, spin: bool, reverse: bool, speed: f32, shape: Shape, dropdown_open: bool, speed_label: &str) {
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
            rotation,
            flat_angle,
            self.vsync,
            spin,
            reverse,
            speed,
            shape,
            dropdown_open,
            speed_label,
            fps,
        );

        if vertices.len() > 160_000 {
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
                            r: 18.0 / 255.0,
                            g: 18.0 / 255.0,
                            b: 18.0 / 255.0,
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

fn make_vertices(
    width: f32,
    height: f32,
    rotation: Quat,
    flat_angle: f32,
    vsync: bool,
    spin: bool,
    reverse: bool,
    speed: f32,
    shape: Shape,
    dropdown_open: bool,
    speed_label: &str,
    fps: f32,
) -> Vec<Vertex> {
    let mut vertices = Vec::with_capacity(160_000);
    let white = [234.0 / 255.0, 234.0 / 255.0, 234.0 / 255.0, 1.0];
    let gray = [160.0 / 255.0, 160.0 / 255.0, 160.0 / 255.0, 1.0];

    if shape.is_globe() {
        draw_globe(&mut vertices, width, height, rotation, globe_data(shape));
    } else {
        let (points, edges) = polyhedron_geometry(shape);
        let poly_rotation = if shape.is_flat() {
            Quat::from_axis_angle([0.0, 0.0, 1.0], flat_angle)
        } else {
            rotation
        };
        draw_polyhedron(&mut vertices, width, height, poly_rotation, &points, &edges);
    }

    let fps_text = format!("FPS {}", fps.round() as u32);
    push_text_right(&mut vertices, width, height, right_row_y(0), &fps_text, 2.0, gray);

    let size_text = format!("{} x {}", width.round() as u32, height.round() as u32);
    push_text_right(&mut vertices, width, height, right_row_y(1), &size_text, 2.0, gray);

    let left = panel_left(width);
    let top = panel_top(height);

    let dropdown_y = panel_row_y(top, 0);
    add_rect(&mut vertices, left, dropdown_y, PANEL_W, 2.0, width, height, 0.0, white);
    add_rect(&mut vertices, left, dropdown_y + 20.0, PANEL_W, 2.0, width, height, 0.0, white);
    add_rect(&mut vertices, left, dropdown_y, 2.0, 22.0, width, height, 0.0, white);
    add_rect(&mut vertices, left + PANEL_W - 2.0, dropdown_y, 2.0, 22.0, width, height, 0.0, white);
    push_text(&mut vertices, shape.label(), left + 8.0, dropdown_y + 3.0, 2.0, gray, width, height);
    push_text(&mut vertices, "v", left + PANEL_W - 16.0, dropdown_y + 3.0, 2.0, gray, width, height);
    if dropdown_open {
        for (index, option) in SHAPES.iter().enumerate() {
            let option_y = dropdown_y - (index as f32 + 1.0) * 22.0;
            push_text(&mut vertices, option.label(), left + 8.0, option_y + 3.0, 2.0, gray, width, height);
        }
    }

    let vsync_label = if vsync { "VSync On" } else { "VSync Off" };
    push_panel_toggle(&mut vertices, width, height, left, panel_row_y(top, 1), vsync_label, vsync, white, gray);

    let spin_label = if spin { "Spin On" } else { "Spin Off" };
    push_panel_toggle(&mut vertices, width, height, left, panel_row_y(top, 2), spin_label, spin, white, gray);

    let reverse_label = if reverse { "Reverse On" } else { "Reverse Off" };
    push_panel_toggle(&mut vertices, width, height, left, panel_row_y(top, 3), reverse_label, reverse, white, gray);

    let speed_row_y = panel_row_y(top, 4);
    push_text(&mut vertices, speed_label, left + 24.0, speed_row_y, 2.0, gray, width, height);
    let track_left = left + 24.0;
    let track_width = PANEL_W - 24.0;
    let ratio = ((speed - SPEED_MIN) / (SPEED_MAX - SPEED_MIN)).clamp(0.0, 1.0);
    let bar_y = speed_row_y + 22.0;
    add_rect(&mut vertices, track_left, bar_y, track_width, 2.0, width, height, 0.0, gray);
    add_rect(&mut vertices, track_left, bar_y, track_width * ratio, 2.0, width, height, 0.0, white);

    let reset_row_y = panel_row_y(top, 4) + 32.0;
    add_rect(&mut vertices, left, reset_row_y, PANEL_W, 2.0, width, height, 0.0, white);
    add_rect(&mut vertices, left, reset_row_y + 20.0, PANEL_W, 2.0, width, height, 0.0, white);
    add_rect(&mut vertices, left, reset_row_y, 2.0, 22.0, width, height, 0.0, white);
    add_rect(&mut vertices, left + PANEL_W - 2.0, reset_row_y, 2.0, 22.0, width, height, 0.0, white);
    let reset_w = text_width("Reset", 2.0);
    let reset_x = left + (PANEL_W - reset_w) * 0.5;
    push_text(&mut vertices, "Reset", reset_x, reset_row_y + 3.0, 2.0, gray, width, height);

    vertices
}

fn right_row_y(index: usize) -> f32 {
    16.0 + index as f32 * 26.0
}

fn panel_left(width: f32) -> f32 {
    width - PANEL_W - PANEL_MARGIN
}

fn panel_top(height: f32) -> f32 {
    height - PANEL_H - PANEL_MARGIN
}

fn panel_row_y(top: f32, index: usize) -> f32 {
    top + index as f32 * PANEL_ROW_H
}

fn push_text_right(
    vertices: &mut Vec<Vertex>,
    width: f32,
    height: f32,
    row_y: f32,
    label: &str,
    scale: f32,
    color: [f32; 4],
) {
    let text_w = text_width(label, scale);
    push_text(vertices, label, width - 16.0 - text_w, row_y, scale, color, width, height);
}

fn push_panel_toggle(
    vertices: &mut Vec<Vertex>,
    width: f32,
    height: f32,
    left: f32,
    row_y: f32,
    label: &str,
    checked: bool,
    white: [f32; 4],
    gray: [f32; 4],
) {
    let cb = 16.0_f32;
    let cb_border = 2.0_f32;
    add_rect(vertices, left, row_y, cb, cb_border, width, height, 0.0, white);
    add_rect(vertices, left, row_y + cb - cb_border, cb, cb_border, width, height, 0.0, white);
    add_rect(vertices, left, row_y, cb_border, cb, width, height, 0.0, white);
    add_rect(vertices, left + cb - cb_border, row_y, cb_border, cb, width, height, 0.0, white);
    if checked {
        let inset = 4.0_f32;
        add_rect(vertices, left + inset, row_y + inset, cb - inset * 2.0, cb - inset * 2.0, width, height, 0.0, white);
    }
    push_text(vertices, label, left + cb + 8.0, row_y, 2.0, gray, width, height);
}

fn speed_from_x(x: f32, track_left: f32, track_width: f32) -> f32 {
    let ratio = ((x - track_left) / track_width).clamp(0.0, 1.0);
    SPEED_MIN + ratio * (SPEED_MAX - SPEED_MIN)
}

#[derive(Clone, Copy)]
struct Quat {
    w: f32,
    x: f32,
    y: f32,
    z: f32,
}

impl Quat {
    fn from_axis_angle(axis: [f32; 3], angle: f32) -> Self {
        let (s, c) = (angle * 0.5).sin_cos();
        Self { w: c, x: axis[0] * s, y: axis[1] * s, z: axis[2] * s }
    }

    fn multiply(self, rhs: Self) -> Self {
        Self {
            w: self.w * rhs.w - self.x * rhs.x - self.y * rhs.y - self.z * rhs.z,
            x: self.w * rhs.x + self.x * rhs.w + self.y * rhs.z - self.z * rhs.y,
            y: self.w * rhs.y - self.x * rhs.z + self.y * rhs.w + self.z * rhs.x,
            z: self.w * rhs.z + self.x * rhs.y - self.y * rhs.x + self.z * rhs.w,
        }
    }

    fn rotate(self, v: [f32; 3]) -> [f32; 3] {
        let tx = 2.0 * (self.y * v[2] - self.z * v[1]);
        let ty = 2.0 * (self.z * v[0] - self.x * v[2]);
        let tz = 2.0 * (self.x * v[1] - self.y * v[0]);
        [
            v[0] + self.w * tx + (self.y * tz - self.z * ty),
            v[1] + self.w * ty + (self.z * tx - self.x * tz),
            v[2] + self.w * tz + (self.x * ty - self.y * tx),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Triangle,
    Square,
    Cube,
    Octahedron,
    Icosahedron,
    Geodesic1,
    Geodesic2,
    GlobeMap1,
    GlobeMap2,
}

const SHAPES: [Shape; 9] = [
    Shape::Triangle,
    Shape::Square,
    Shape::Cube,
    Shape::Octahedron,
    Shape::Icosahedron,
    Shape::Geodesic1,
    Shape::Geodesic2,
    Shape::GlobeMap1,
    Shape::GlobeMap2,
];

impl Shape {
    fn label(self) -> &'static str {
        match self {
            Shape::Triangle => "Triangle",
            Shape::Square => "Square",
            Shape::Cube => "Cube",
            Shape::Octahedron => "Octahedron",
            Shape::Icosahedron => "Icosahedron",
            Shape::Geodesic1 => "Geodesic 1",
            Shape::Geodesic2 => "Geodesic 2",
            Shape::GlobeMap1 => "Globe map1",
            Shape::GlobeMap2 => "Globe map2",
        }
    }

    fn is_globe(self) -> bool {
        matches!(self, Shape::GlobeMap1 | Shape::GlobeMap2)
    }

    fn is_flat(self) -> bool {
        matches!(self, Shape::Triangle | Shape::Square)
    }
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn sphere_midpoint(
    points: &mut Vec<[f32; 3]>,
    cache: &mut HashMap<u64, usize>,
    a: usize,
    b: usize,
) -> usize {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    let key = ((lo as u64) << 32) | (hi as u64);
    if let Some(&index) = cache.get(&key) {
        return index;
    }
    let pa = points[a];
    let pb = points[b];
    let mut m = [pa[0] + pb[0], pa[1] + pb[1], pa[2] + pb[2]];
    let len = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2])
        .sqrt()
        .max(0.0001);
    m = [m[0] / len, m[1] / len, m[2] / len];
    let index = points.len();
    points.push(m);
    cache.insert(key, index);
    index
}

fn icosahedron_geometry(level: usize) -> (Vec<[f32; 3]>, Vec<(usize, usize)>) {
    const PHI: f32 = 1.618_034;
    let base = [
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
    let mut points: Vec<[f32; 3]> = base
        .iter()
        .map(|v| [v[0] / norm, v[1] / norm, v[2] / norm])
        .collect();

    let mut min_edge = f32::MAX;
    for i in 0..12 {
        for j in (i + 1)..12 {
            let d = dist3(points[i], points[j]);
            if d < min_edge {
                min_edge = d;
            }
        }
    }
    let threshold = min_edge * 1.05;

    let mut faces: Vec<(usize, usize, usize)> = Vec::new();
    for i in 0..12 {
        for j in (i + 1)..12 {
            for k in (j + 1)..12 {
                if dist3(points[i], points[j]) <= threshold
                    && dist3(points[j], points[k]) <= threshold
                    && dist3(points[i], points[k]) <= threshold
                {
                    faces.push((i, j, k));
                }
            }
        }
    }

    for _ in 0..level {
        let mut cache: HashMap<u64, usize> = HashMap::new();
        let mut next_faces: Vec<(usize, usize, usize)> = Vec::new();
        for &(a, b, c) in &faces {
            let ab = sphere_midpoint(&mut points, &mut cache, a, b);
            let bc = sphere_midpoint(&mut points, &mut cache, b, c);
            let ca = sphere_midpoint(&mut points, &mut cache, c, a);
            next_faces.push((a, ab, ca));
            next_faces.push((b, bc, ab));
            next_faces.push((c, ca, bc));
            next_faces.push((ab, bc, ca));
        }
        faces = next_faces;
    }

    let mut edges: Vec<(usize, usize)> = Vec::new();
    for &(a, b, c) in &faces {
        for (x, y) in [(a, b), (b, c), (c, a)] {
            let (lo, hi) = if x < y { (x, y) } else { (y, x) };
            if !edges.iter().any(|&(ex, ey)| ex == lo && ey == hi) {
                edges.push((lo, hi));
            }
        }
    }
    (points, edges)
}

fn polyhedron_geometry(shape: Shape) -> (Vec<[f32; 3]>, Vec<(usize, usize)>) {
    match shape {
        Shape::Triangle => (
            vec![[0.0, 0.9, 0.0], [-0.78, -0.45, 0.0], [0.78, -0.45, 0.0]],
            vec![(0, 1), (1, 2), (2, 0)],
        ),
        Shape::Square => (
            vec![
                [-0.7, -0.7, 0.0],
                [0.7, -0.7, 0.0],
                [0.7, 0.7, 0.0],
                [-0.7, 0.7, 0.0],
            ],
            vec![(0, 1), (1, 2), (2, 3), (3, 0)],
        ),
        Shape::Cube => {
            let mut points = Vec::new();
            for &x in &[-1.0_f32, 1.0] {
                for &y in &[-1.0_f32, 1.0] {
                    for &z in &[-1.0_f32, 1.0] {
                        points.push([x * 0.6, y * 0.6, z * 0.6]);
                    }
                }
            }
            let idx = |x: usize, y: usize, z: usize| x * 4 + y * 2 + z;
            let mut edges = Vec::new();
            for x in 0..2 {
                for y in 0..2 {
                    edges.push((idx(x, y, 0), idx(x, y, 1)));
                }
            }
            for x in 0..2 {
                for z in 0..2 {
                    edges.push((idx(x, 0, z), idx(x, 1, z)));
                }
            }
            for y in 0..2 {
                for z in 0..2 {
                    edges.push((idx(0, y, z), idx(1, y, z)));
                }
            }
            (points, edges)
        }
        Shape::Octahedron => {
            let points = vec![
                [1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0],
            ];
            let mut edges = Vec::new();
            for a in 0..6 {
                for b in (a + 1)..6 {
                    let opposite = points[a][0] == -points[b][0]
                        && points[a][1] == -points[b][1]
                        && points[a][2] == -points[b][2];
                    if !opposite {
                        edges.push((a, b));
                    }
                }
            }
            (points, edges)
        }
        Shape::Icosahedron => icosahedron_geometry(0),
        Shape::Geodesic1 => icosahedron_geometry(1),
        Shape::Geodesic2 => icosahedron_geometry(2),
        _ => (Vec::new(), Vec::new()),
    }
}

fn draw_polyhedron(
    vertices: &mut Vec<Vertex>,
    width: f32,
    height: f32,
    rotation: Quat,
    points: &[[f32; 3]],
    edges: &[(usize, usize)],
) {
    let radius = width.min(height) * 0.32;
    let cx = width * 0.5;
    let cy = height * 0.5;
    let focal = 3.0_f32;

    let mut projected: Vec<(f32, f32, f32)> = Vec::with_capacity(points.len());
    for p in points {
        let rotated = rotation.rotate(*p);
        let persp = focal / (focal - rotated[2]);
        projected.push((
            cx + rotated[0] * radius * persp,
            cy - rotated[1] * radius * persp,
            rotated[2],
        ));
    }

    for &(i, j) in edges {
        let (x1, y1, z1) = projected[i];
        let (x2, y2, z2) = projected[j];
        let depth = ((z1 + z2) * 0.5 + 1.0) * 0.5;
        let shade = 0.3 + 0.7 * depth.clamp(0.0, 1.0);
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

static GLOBE_MAP1: OnceLock<Vec<Vec<[f32; 2]>>> = OnceLock::new();
static GLOBE_MAP2: OnceLock<Vec<Vec<[f32; 2]>>> = OnceLock::new();
static GLOBE_GRATICULE: OnceLock<Vec<Vec<[f32; 2]>>> = OnceLock::new();

fn globe_data(shape: Shape) -> &'static Vec<Vec<[f32; 2]>> {
    match shape {
        Shape::GlobeMap1 => {
            GLOBE_MAP1.get_or_init(|| parse_topology(include_bytes!("../assets/map1.json")))
        }
        _ => GLOBE_MAP2.get_or_init(|| parse_topology(include_bytes!("../assets/map2.json"))),
    }
}

fn globe_graticule() -> &'static Vec<Vec<[f32; 2]>> {
    GLOBE_GRATICULE.get_or_init(build_graticule)
}

fn build_graticule() -> Vec<Vec<[f32; 2]>> {
    let mut lines = Vec::new();
    for lat in [-60.0_f32, -30.0, 0.0, 30.0, 60.0] {
        let mut points = Vec::new();
        let mut lon = -180.0_f32;
        while lon <= 180.0 {
            points.push([lon, lat]);
            lon += 5.0;
        }
        lines.push(points);
    }
    let mut lon = -180.0_f32;
    while lon < 180.0 {
        let mut points = Vec::new();
        let mut lat = -80.0_f32;
        while lat <= 80.0 {
            points.push([lon, lat]);
            lat += 5.0;
        }
        lines.push(points);
        lon += 30.0;
    }
    lines
}

fn parse_topology(bytes: &[u8]) -> Vec<Vec<[f32; 2]>> {
    let root: serde_json::Value =
        serde_json::from_slice(bytes).expect("invalid map-geography.json");
    let scale = &root["transform"]["scale"];
    let translate = &root["transform"]["translate"];
    let sx = scale[0].as_f64().unwrap_or(1.0);
    let sy = scale[1].as_f64().unwrap_or(1.0);
    let tx = translate[0].as_f64().unwrap_or(0.0);
    let ty = translate[1].as_f64().unwrap_or(0.0);

    let mut arcs: Vec<Vec<[f32; 2]>> = Vec::new();
    if let Some(arc_array) = root["arcs"].as_array() {
        for arc in arc_array {
            let mut x = 0.0_f64;
            let mut y = 0.0_f64;
            let mut points = Vec::new();
            if let Some(deltas) = arc.as_array() {
                for delta in deltas {
                    if let Some(parts) = delta.as_array() {
                        if parts.len() >= 2 {
                            x += parts[0].as_f64().unwrap_or(0.0);
                            y += parts[1].as_f64().unwrap_or(0.0);
                            points.push([(tx + sx * x) as f32, (ty + sy * y) as f32]);
                        }
                    }
                }
            }
            arcs.push(points);
        }
    }

    let mut lines = Vec::new();
    if let Some(geometry) = root["objects"].get("countries") {
        collect_geometry(geometry, &arcs, &mut lines);
    }
    lines
}

fn collect_geometry(
    node: &serde_json::Value,
    arcs: &[Vec<[f32; 2]>],
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    match node.get("type").and_then(|value| value.as_str()) {
        Some("GeometryCollection") => {
            if let Some(children) = node.get("geometries").and_then(|value| value.as_array()) {
                for child in children {
                    collect_geometry(child, arcs, out);
                }
            }
        }
        Some("Polygon") => {
            if let Some(rings) = node.get("arcs").and_then(|value| value.as_array()) {
                for ring in rings {
                    line_from_arcs(ring, arcs, out);
                }
            }
        }
        Some("MultiPolygon") => {
            if let Some(polygons) = node.get("arcs").and_then(|value| value.as_array()) {
                for polygon in polygons {
                    if let Some(rings) = polygon.as_array() {
                        for ring in rings {
                            line_from_arcs(ring, arcs, out);
                        }
                    }
                }
            }
        }
        Some("MultiLineString") => {
            if let Some(parts) = node.get("arcs").and_then(|value| value.as_array()) {
                for part in parts {
                    line_from_arcs(part, arcs, out);
                }
            }
        }
        Some("LineString") => {
            if let Some(sequence) = node.get("arcs") {
                line_from_arcs(sequence, arcs, out);
            }
        }
        _ => {}
    }
}

fn line_from_arcs(
    sequence: &serde_json::Value,
    arcs: &[Vec<[f32; 2]>],
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    let mut points: Vec<[f32; 2]> = Vec::new();
    if let Some(items) = sequence.as_array() {
        for item in items {
            let index = item.as_i64().unwrap_or(0);
            let (arc_index, reversed) = if index < 0 {
                ((!index) as usize, true)
            } else {
                (index as usize, false)
            };
            if let Some(arc) = arcs.get(arc_index) {
                if reversed {
                    for point in arc.iter().rev() {
                        push_unique_point(&mut points, *point);
                    }
                } else {
                    for point in arc.iter() {
                        push_unique_point(&mut points, *point);
                    }
                }
            }
        }
    }
    if points.len() > 1 {
        out.push(points);
    }
}

fn push_unique_point(points: &mut Vec<[f32; 2]>, point: [f32; 2]) {
    if points.last() != Some(&point) {
        points.push(point);
    }
}

fn project_lonlat(
    lonlat: [f32; 2],
    rotation: Quat,
    radius: f32,
    cx: f32,
    cy: f32,
    focal: f32,
) -> (f32, f32, f32) {
    let lon = lonlat[0].to_radians();
    let lat = lonlat[1].to_radians();
    let point = [lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()];
    let rotated = rotation.rotate(point);
    let persp = focal / (focal - rotated[2]);
    (
        cx + rotated[0] * radius * persp,
        cy - rotated[1] * radius * persp,
        rotated[2],
    )
}

fn draw_globe(
    vertices: &mut Vec<Vertex>,
    width: f32,
    height: f32,
    rotation: Quat,
    lines: &[Vec<[f32; 2]>],
) {
    let radius = width.min(height) * 0.32;
    let cx = width * 0.5;
    let cy = height * 0.5;
    let focal = 3.0_f32;

    for line in globe_graticule() {
        draw_globe_line(vertices, line, rotation, radius, cx, cy, focal, width, height, 0.35);
    }
    for line in lines {
        draw_globe_line(vertices, line, rotation, radius, cx, cy, focal, width, height, 0.85);
    }
}

fn draw_globe_line(
    vertices: &mut Vec<Vertex>,
    line: &[[f32; 2]],
    rotation: Quat,
    radius: f32,
    cx: f32,
    cy: f32,
    focal: f32,
    width: f32,
    height: f32,
    brightness: f32,
) {
    for pair in line.windows(2) {
        let a = project_lonlat(pair[0], rotation, radius, cx, cy, focal);
        let b = project_lonlat(pair[1], rotation, radius, cx, cy, focal);
        if a.2 <= 0.0 || b.2 <= 0.0 {
            continue;
        }
        let depth = ((a.2 + b.2) * 0.5).clamp(0.0, 1.0);
        let shade = (0.2 + brightness * depth).clamp(0.0, 1.0);
        add_line(
            vertices,
            a.0,
            a.1,
            b.0,
            b.1,
            2.0,
            width,
            height,
            [shade, shade, shade, 1.0],
        );
    }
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





enum RenderCommand {
    Resize(u32, u32),
    SetVsync(bool),
    ToggleSpin,
    ToggleReverse,
    SetSpeed(f32),
    SetSpeedInput(Option<String>),
    RotateBy { dx: f32, dy: f32 },
    Reset,
    SetDropdown(bool),
    SelectShape(Shape),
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
    drag_last: Option<(f32, f32)>,
    speed_drag: bool,
    speed: f32,
    speed_edit: bool,
    speed_buf: String,
    dropdown_open: bool,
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
                let cursor = (logical.x, logical.y);
                self.cursor = Some(cursor);
                if self.speed_drag {
                    let size = window.inner_size().to_logical::<f32>(window.scale_factor());
                    let track_left = panel_left(size.width) + 24.0;
                    let track_width = PANEL_W - 24.0;
                    let speed = speed_from_x(cursor.0, track_left, track_width);
                    self.speed = speed;
                    if let Some(tx) = self.tx.as_ref() {
                        let _ = tx.send(RenderCommand::SetSpeed(speed));
                    }
                } else if let Some(last) = self.drag_last {
                    let dx = cursor.0 - last.0;
                    let dy = cursor.1 - last.1;
                    if let Some(tx) = self.tx.as_ref() {
                        let _ = tx.send(RenderCommand::RotateBy { dx, dy });
                    }
                    self.drag_last = Some(cursor);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some((cx, cy)) = self.cursor {
                    let size = window.inner_size().to_logical::<f32>(window.scale_factor());
                    let left = panel_left(size.width);
                    let top = panel_top(size.height);
                    let row_dd = panel_row_y(top, 0);
                    let row_vs = panel_row_y(top, 1);
                    let row_sp = panel_row_y(top, 2);
                    let row_rv = panel_row_y(top, 3);
                    let row_speed = panel_row_y(top, 4);
                    let row_reset = panel_row_y(top, 4) + 32.0;
                    let in_panel = cx >= left && cx <= left + PANEL_W;
                    let header_hit = in_panel && cy >= row_dd && cy <= row_dd + 22.0;
                    if self.dropdown_open {
                        if header_hit {
                            self.dropdown_open = false;
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetDropdown(false));
                            }
                        } else if in_panel && cy < row_dd && cy >= row_dd - (SHAPES.len() as f32) * 22.0 {
                            let index = ((row_dd - cy) / 22.0).floor() as usize;
                            if index < SHAPES.len() {
                                if let Some(tx) = self.tx.as_ref() {
                                    let _ = tx.send(RenderCommand::SelectShape(SHAPES[index]));
                                }
                            }
                            self.dropdown_open = false;
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetDropdown(false));
                            }
                        } else {
                            self.dropdown_open = false;
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetDropdown(false));
                            }
                        }
                    } else if header_hit {
                        self.dropdown_open = true;
                        if let Some(tx) = self.tx.as_ref() {
                            let _ = tx.send(RenderCommand::SetDropdown(true));
                        }
                    } else if in_panel {
                        if cy >= row_vs && cy <= row_vs + 22.0 {
                            self.vsync = !self.vsync;
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetVsync(self.vsync));
                            }
                        } else if cy >= row_sp && cy <= row_sp + 22.0 {
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::ToggleSpin);
                            }
                        } else if cy >= row_rv && cy <= row_rv + 22.0 {
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::ToggleReverse);
                            }
                        } else if cy >= row_speed && cy <= row_speed + 18.0 {
                            self.speed_edit = true;
                            self.speed_buf = format!("{:.2}", self.speed);
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetSpeedInput(Some(self.speed_buf.clone())));
                            }
                        } else if cy >= row_speed + 18.0 && cy <= row_speed + 26.0 {
                            self.speed_edit = false;
                            self.speed_drag = true;
                            let track_left = left + 24.0;
                            let track_width = PANEL_W - 24.0;
                            let speed = speed_from_x(cx, track_left, track_width);
                            self.speed = speed;
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetSpeedInput(None));
                                let _ = tx.send(RenderCommand::SetSpeed(speed));
                            }
                        } else if cy >= row_reset && cy <= row_reset + 22.0 {
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::Reset);
                            }
                        }
                    } else {
                        self.drag_last = Some((cx, cy));
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.drag_last = None;
                self.speed_drag = false;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if self.speed_edit && event.state == ElementState::Pressed {
                    match &event.logical_key {
                        Key::Character(text) => {
                            for ch in text.chars() {
                                if ch.is_ascii_digit() || ch == '.' {
                                    if self.speed_buf.len() < 12 {
                                        self.speed_buf.push(ch);
                                    }
                                }
                            }
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetSpeedInput(Some(self.speed_buf.clone())));
                            }
                        }
                        Key::Named(NamedKey::Backspace) => {
                            self.speed_buf.pop();
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetSpeedInput(Some(self.speed_buf.clone())));
                            }
                        }
                        Key::Named(NamedKey::Enter) => {
                            if let Ok(value) = self.speed_buf.trim().parse::<f32>() {
                                let value = value.clamp(SPEED_MIN, SPEED_MAX);
                                self.speed = value;
                                if let Some(tx) = self.tx.as_ref() {
                                    let _ = tx.send(RenderCommand::SetSpeed(value));
                                }
                            }
                            self.speed_edit = false;
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetSpeedInput(None));
                            }
                        }
                        Key::Named(NamedKey::Escape) => {
                            self.speed_edit = false;
                            if let Some(tx) = self.tx.as_ref() {
                                let _ = tx.send(RenderCommand::SetSpeedInput(None));
                            }
                        }
                        _ => {}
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
    let mut yaw = -105.0_f32.to_radians();
    let mut pitch = 30.0_f32.to_radians();
    let mut spin = true;
    let mut reverse = true;
    let mut shape = Shape::Geodesic2;
    let mut dropdown_open = false;
    let mut speed = 0.10_f32;
    let mut speed_input: Option<String> = None;
    let mut last_tick = Instant::now();

    loop {
        loop {
            match rx.try_recv() {
                Ok(RenderCommand::Resize(w, h)) => gpu.resize(PhysicalSize::new(w, h)),
                Ok(RenderCommand::SetVsync(v)) => gpu.set_vsync(v),
                Ok(RenderCommand::ToggleSpin) => spin = !spin,
                Ok(RenderCommand::ToggleReverse) => reverse = !reverse,
                Ok(RenderCommand::SetDropdown(value)) => dropdown_open = value,
                Ok(RenderCommand::SelectShape(value)) => shape = value,
                Ok(RenderCommand::SetSpeed(value)) => {
                    speed = value.clamp(SPEED_MIN, SPEED_MAX);
                }
                Ok(RenderCommand::SetSpeedInput(value)) => {
                    speed_input = value;
                }
                Ok(RenderCommand::RotateBy { dx, dy }) => {
                    yaw = (yaw + dx * 0.01).rem_euclid(std::f32::consts::TAU);
                    pitch = (pitch + dy * 0.01).clamp(-PITCH_LIMIT, PITCH_LIMIT);
                }
                Ok(RenderCommand::Reset) => {
                    yaw = -105.0_f32.to_radians();
                    pitch = 30.0_f32.to_radians();
                }
                Ok(RenderCommand::Exit) => return,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        }

        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f32();
        last_tick = now;
        if spin {
            let direction = if reverse { -1.0 } else { 1.0 };
            yaw = (yaw + dt * speed * direction).rem_euclid(std::f32::consts::TAU);
        }

        let speed_label = match &speed_input {
            Some(buffer) => format!("Speed {}", buffer),
            None => format!("Speed {:.2}", speed),
        };
        let rotation = Quat::from_axis_angle([1.0, 0.0, 0.0], pitch)
            .multiply(Quat::from_axis_angle([0.0, 1.0, 0.0], yaw));
        gpu.render(
            &window,
            fps,
            rotation,
            -(yaw + 105.0_f32.to_radians()),
            spin,
            reverse,
            speed,
            shape,
            dropdown_open,
            &speed_label,
        );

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
        drag_last: None,
        speed_drag: false,
        speed: 0.9,
        speed_edit: false,
    speed_buf: String::new(),
    dropdown_open: false,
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
