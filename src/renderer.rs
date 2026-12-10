use crate::{
    Backend,
    i18n::{Language, text},
    language_windows, load_icon_rgba,
    native::{self, Surface, SurfaceSize},
    placement,
    scene::*,
};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow},
    keyboard::{Key, NamedKey},
    platform::windows::WindowAttributesExtWindows,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Icon, Window, WindowId},
};

const INITIAL_YAW: f32 = -105.0_f32.to_radians();
const INITIAL_PITCH: f32 = 30.0_f32.to_radians();

struct RenderWindowApp {
    backend: Backend,
    wanted: Option<native::Adapter>,
    initial_size: (u32, u32),
    // 显卡资源（尤其是 WGL 和 D3D9）必须在本线程释放，且早于窗口句柄的销毁
    gpu: Option<Box<dyn Surface>>,
    reported_frame: bool,
    hud: HudCache,
    window: Option<Window>,
    configured_size: SurfaceSize,
    configured_vsync: bool,
    error: Option<String>,
    assigned: Option<(i32, i32)>,
    moved: bool,
    started: Instant,
    occluded: bool,
    retry: Option<Instant>,
    cursor: Option<(f32, f32)>,
    drag: Option<(f32, f32)>,
    speed_drag: bool,
    speed_input: Option<String>,
    settings: SettingsView,
    vsync: bool,
    spin: bool,
    reverse: bool,
    speed: f32,
    yaw: f32,
    pitch: f32,
    shape: Shape,
    tick: Instant,
    fps_start: Instant,
    frames: u32,
    fps: f32,
}

impl RenderWindowApp {
    fn new(backend: Backend, initial_size: (u32, u32), vsync: bool) -> Self {
        let now = Instant::now();
        Self {
            backend,
            wanted: None,
            initial_size,
            gpu: None,
            reported_frame: false,
            hud: HudCache::default(),
            window: None,
            configured_size: SurfaceSize::new(0, 0),
            configured_vsync: vsync,
            error: None,
            assigned: None,
            moved: false,
            started: now,
            occluded: false,
            retry: None,
            cursor: None,
            drag: None,
            speed_drag: false,
            speed_input: None,
            settings: SettingsView::default(),
            vsync,
            spin: true,
            reverse: true,
            speed: 0.10,
            yaw: INITIAL_YAW,
            pitch: INITIAL_PITCH,
            shape: Shape::Icosahedron,
            tick: now,
            fps_start: now,
            frames: 0,
            fps: 0.,
        }
    }

    fn open(&mut self, event_loop: &ActiveEventLoop) -> native::Result<()> {
        let pos = placement::register_window_position();
        self.assigned = Some(pos);
        let (rgba, w, h) = load_icon_rgba();
        let origin = self
            .wanted
            .as_ref()
            .filter(|_| self.backend == Backend::OpenGl)
            .and_then(|a| a.output)
            .unwrap_or(pos);
        let window = event_loop.create_window(
            Window::default_attributes()
                .with_title(text!(render.title, backend = self.backend.label()))
                .with_window_icon(Some(Icon::from_rgba(rgba, w, h)?))
                .with_class_name(language_windows::RENDER_CLASS)
                .with_min_inner_size(LogicalSize::new(400, 300))
                .with_inner_size(LogicalSize::new(self.initial_size.0, self.initial_size.1))
                .with_position(PhysicalPosition::new(origin.0, origin.1)),
        )?;
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            return Err(text!(error.window_handle).into());
        };
        if let Some(lang) = language_windows::launcher_language()
            && lang != Language::current()
        {
            lang.activate();
            window.set_title(&text!(render.title, backend = self.backend.label()));
        }
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        self.gpu = Some(native::create(
            self.backend,
            HWND(handle.hwnd.get() as *mut _),
            w,
            h,
            self.vsync,
            self.wanted.as_ref(),
        )?);
        if let Some(name) = self.gpu.as_ref().and_then(|g| g.gpu_name()) {
            use std::io::Write;
            let _ = writeln!(std::io::stdout(), "GPU: {name}");
        }
        window.set_title(&self.title());
        self.configured_size = SurfaceSize::new(w, h);
        self.configured_vsync = self.vsync;
        self.started = Instant::now();
        self.tick = self.started;
        self.fps_start = self.started;
        window.request_redraw();
        self.window = Some(window);
        Ok(())
    }

    fn draw(&mut self) -> native::Result<bool> {
        let window = self.window.as_ref().unwrap();
        let gpu = self.gpu.as_mut().unwrap();
        let size = window.inner_size();
        if self.configured_size != size || self.configured_vsync != self.vsync {
            gpu.configure(size.width, size.height, self.vsync)?;
            self.configured_size = size;
            self.configured_vsync = self.vsync;
        }
        let logical = size.to_logical::<f32>(window.scale_factor());
        let now = Instant::now();
        let dt = (now - self.tick).as_secs_f32().min(0.25);
        self.tick = now;
        if self.spin {
            let delta = if self.reverse {
                -self.speed
            } else {
                self.speed
            };
            self.yaw = (self.yaw + dt * delta).rem_euclid(std::f32::consts::TAU);
        }
        let rotation = Quat::from_axis_angle([1., 0., 0.], self.pitch)
            .multiply(Quat::from_axis_angle([0., 1., 0.], self.yaw));
        let vertices = make_vertices(
            &mut self.hud,
            Language::current(),
            window.scale_factor() as f32,
            logical.width,
            logical.height,
            rotation,
            INITIAL_YAW - self.yaw,
            gpu.vsync(),
            self.spin,
            self.reverse,
            self.speed,
            self.shape,
            self.settings,
            self.speed_input.as_deref(),
            self.fps,
        )?;
        let presented = gpu.draw(&vertices)?;
        if presented && !self.reported_frame {
            self.reported_frame = true;
            if let Some(report) = gpu.api_report() {
                use std::io::Write;
                let _ = writeln!(std::io::stdout(), "{report}");
            }
        }
        self.frames += u32::from(presented);
        let elapsed = now - self.fps_start;
        if elapsed.as_secs_f32() >= 0.5 {
            self.fps = self.frames as f32 / elapsed.as_secs_f32();
            self.frames = 0;
            self.fps_start = now;
        }
        Ok(presented)
    }

    fn title(&self) -> String {
        let title = text!(render.title, backend = self.backend.label());
        match self.gpu.as_ref().and_then(|g| g.gpu_name()) {
            Some(name) => format!("{title} — {name}"),
            None => title,
        }
    }
    fn click(&mut self, x: f32, y: f32, size: LogicalSize<f32>) {
        let left = panel_left(size.width);
        let top = panel_top(size.height);
        let [reset, toggle] = panel_buttons(left, top);
        if toggle.contains(x, y) {
            self.settings = match self.settings {
                SettingsView::Hidden => SettingsView::Expanded,
                _ => SettingsView::Hidden,
            };
            self.speed_input = None;
            self.speed_drag = false;
            self.drag = None;
            return;
        }
        match self.settings {
            SettingsView::Hidden => {
                self.drag = Some((x, y));
                return;
            }
            SettingsView::ShapeMenu => {
                if let Some(shape) = ShapeMenuLayout::new(size.width, size.height).shape_at(x, y) {
                    self.shape = shape;
                }
                self.settings = SettingsView::Expanded;
                return;
            }
            SettingsView::Expanded => (),
        }
        let row = |n| panel_row_y(top, n);
        let in_panel = (left..=left + PANEL_W).contains(&x);
        let hit = |n| in_panel && (row(n)..=row(n) + 22.).contains(&y);
        if hit(0) {
            self.settings = SettingsView::ShapeMenu;
            self.speed_input = None;
        } else if hit(1) {
            self.vsync = !self.vsync;
        } else if hit(2) {
            self.spin = !self.spin;
        } else if hit(3) {
            self.reverse = !self.reverse;
        } else if in_panel && (row(4)..row(4) + 18.).contains(&y) {
            self.speed_input = Some(format!("{:.2}", self.speed));
        } else if in_panel && (row(4) + 18. ..=row(4) + 26.).contains(&y) {
            self.speed_input = None;
            self.speed_drag = true;
            self.speed = speed_from_x(x, left + 24., PANEL_W - 24.);
        } else if reset.contains(x, y) {
            self.yaw = INITIAL_YAW;
            self.pitch = INITIAL_PITCH;
        } else {
            self.drag = Some((x, y));
        }
    }
}

impl ApplicationHandler<Language> for RenderWindowApp {
    fn user_event(&mut self, _: &ActiveEventLoop, lang: Language) {
        lang.activate();
        if let Some(window) = &self.window {
            window.set_title(&self.title());
            window.request_redraw();
        }
    }
    fn resumed(&mut self, e: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(error) = self.open(e)
        {
            self.error = Some(error.to_string());
            e.exit();
        }
    }
    fn window_event(&mut self, e: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(window) = &self.window else {
            return;
        };
        if id != window.id() {
            return;
        }
        let size = window.inner_size();
        let logical = size.to_logical::<f32>(window.scale_factor());
        match event {
            WindowEvent::CloseRequested => e.exit(),
            WindowEvent::Occluded(value) => {
                self.occluded = value;
                if !value {
                    window.request_redraw();
                }
            }
            WindowEvent::Resized(size) if size.width != 0 && size.height != 0 => {
                window.request_redraw()
            }
            WindowEvent::RedrawRequested
                if !self.occluded && size.width != 0 && size.height != 0 =>
            {
                self.retry = None;
                match self.draw() {
                    Ok(true) => self.window.as_ref().unwrap().request_redraw(),
                    Ok(false) => self.retry = Some(Instant::now() + Duration::from_millis(40)),
                    Err(error) => {
                        self.error = Some(error.to_string());
                        e.exit();
                    }
                }
            }
            WindowEvent::Moved(p) => {
                if let Some((x, y)) = self.assigned
                    && !self.moved
                    && self.started.elapsed() >= Duration::from_millis(400)
                    && ((p.x - x).abs() > 2 || (p.y - y).abs() > 2)
                {
                    self.moved = true;
                    placement::mark_window_moved(std::process::id());
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(window.scale_factor());
                self.cursor = Some((p.x, p.y));
                if self.speed_drag {
                    self.speed = speed_from_x(p.x, panel_left(logical.width) + 24., PANEL_W - 24.);
                } else if let Some((x, y)) = self.drag {
                    self.yaw = (self.yaw + (p.x - x) * 0.01).rem_euclid(std::f32::consts::TAU);
                    self.pitch = (self.pitch + (p.y - y) * 0.01).clamp(-1.4, 1.4);
                    self.drag = self.cursor;
                }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } => {
                if let Some((x, y)) = self.cursor {
                    self.click(x, y, logical);
                }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Released,
                ..
            }
            | WindowEvent::Focused(false) => {
                self.drag = None;
                self.speed_drag = false;
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let Some(buf) = &mut self.speed_input {
                    match event.logical_key {
                        Key::Character(text) => {
                            for ch in text.chars() {
                                if buf.len() < 12 && (ch.is_ascii_digit() || ch == '.') {
                                    buf.push(ch);
                                }
                            }
                        }
                        Key::Named(NamedKey::Backspace) => {
                            buf.pop();
                        }
                        Key::Named(NamedKey::Enter) => {
                            if let Ok(v) = buf.parse::<f32>() {
                                self.speed = v.clamp(SPEED_MIN, SPEED_MAX);
                            }
                            self.speed_input = None;
                        }
                        Key::Named(NamedKey::Escape) => self.speed_input = None,
                        _ => (),
                    }
                }
            }
            _ => (),
        }
    }
    fn about_to_wait(&mut self, e: &ActiveEventLoop) {
        if let Some(t) = self.retry
            && t > Instant::now()
        {
            e.set_control_flow(ControlFlow::WaitUntil(t));
        } else {
            e.set_control_flow(ControlFlow::Wait);
            if self.retry.take().is_some()
                && let Some(window) = &self.window
            {
                window.request_redraw();
            }
        }
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.gpu = None;
    }
}

pub fn run_render_window(
    backend: Backend,
    width: u32,
    height: u32,
    vsync: bool,
    wanted: Option<native::Adapter>,
) -> Result<(), String> {
    let events = language_windows::render_event_loop().map_err(|e| e.to_string())?;
    let mut app = RenderWindowApp::new(backend, (width, height), vsync);
    app.wanted = wanted;
    let result = events.run_app(&mut app);
    if app.assigned.is_some() {
        placement::unregister_window(std::process::id());
    }
    result.map_err(|e| e.to_string())?;
    app.error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_toggle_preserves_values_and_releases_hidden_controls() {
        let mut app = RenderWindowApp::new(Backend::Software, (400, 300), false);
        let size = LogicalSize::new(400., 300.);
        let reset = |app: &mut RenderWindowApp| app.click(230., 271., size);
        let toggle = |app: &mut RenderWindowApp| app.click(330., 271., size);

        app.yaw = 0.;
        reset(&mut app);
        assert_eq!(app.yaw, 0.);
        assert_eq!(app.drag, Some((230., 271.)));
        toggle(&mut app);
        assert!(app.settings == SettingsView::Expanded);
        assert!(app.drag.is_none());
        app.click(230., 160., size); // 垂直同步
        assert!(app.vsync);
        reset(&mut app);
        assert_eq!(app.yaw, INITIAL_YAW);
        app.click(230., 237., size); // 转速输入框
        assert!(app.speed_input.is_some());
        toggle(&mut app);
        assert!(app.settings == SettingsView::Hidden && app.speed_input.is_none());
        app.click(230., 160., size);
        assert!(app.vsync && app.drag.is_some());
        toggle(&mut app);

        // 在原尺寸下展开菜单，缩小窗口后再点击最后一个形状
        app.click(900., 410., LogicalSize::new(1024., 576.));
        assert!(app.settings == SettingsView::ShapeMenu);
        app.click(330., 109., size);
        assert!(app.settings == SettingsView::Expanded && app.shape == Shape::GlobeMap3);
        app.click(230., 135., size);
        toggle(&mut app);
        assert!(app.settings == SettingsView::Hidden);
        toggle(&mut app);
        assert!(app.settings == SettingsView::Expanded && app.shape == Shape::GlobeMap3);
    }
}
