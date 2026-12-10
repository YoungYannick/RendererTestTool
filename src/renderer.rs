mod globe;
mod motion;
use globe::GlobeZoom;
#[cfg(test)]
pub(crate) use globe::MAX_GLOBE_ZOOM;
use motion::{ShapeFade, ViewReset};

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
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow},
    keyboard::{Key, NamedKey},
    platform::windows::WindowAttributesExtWindows,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Fullscreen, Icon, Window, WindowId},
};

const INITIAL_YAW: f64 = -105.0_f64.to_radians();
const INITIAL_PITCH: f64 = 30.0_f64.to_radians();
const PITCH_LIMIT: f64 = 1.4;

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
    antialias: bool,
    spin: bool,
    reverse: bool,
    speed: f32,
    yaw: f64,
    pitch: f64,
    zoom: GlobeZoom,
    shape: Shape,
    fade: Option<ShapeFade>,
    reset: Option<ViewReset>,
    tick: Instant,
    fps_start: Instant,
    frames: u32,
    fps: f32,
}

impl RenderWindowApp {
    fn new(backend: Backend, initial_size: (u32, u32), vsync: bool, antialias: bool) -> Self {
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
            antialias,
            spin: true,
            reverse: true,
            speed: 0.10,
            yaw: INITIAL_YAW,
            pitch: INITIAL_PITCH,
            zoom: GlobeZoom::default(),
            shape: Shape::Icosahedron,
            fade: None,
            reset: None,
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

    fn advance_view(&mut self, dt: f32) -> (Quat, f32) {
        self.advance_fade(dt);
        let resetting = self.advance_reset(dt);
        let visible = self.shape_frame().visible;
        let globe = visible.is_globe();
        let steering = globe && (self.zoom.moving() || self.drag.is_some());
        self.zoom.advance(dt);
        let scale = self.zoom.factor(visible);
        if self.spin && !steering && !resetting {
            let delta = if self.reverse {
                -self.speed
            } else {
                self.speed
            };
            self.yaw = (self.yaw + f64::from(dt * delta / scale.max(1.)))
                .rem_euclid(std::f64::consts::TAU);
        }
        let (yaw, pitch) = if globe {
            self.zoom.angles(self.yaw, self.pitch)
        } else {
            (self.yaw, self.pitch)
        };
        let rotation = Quat::from_axis_angle([1., 0., 0.], pitch as f32)
            .multiply(Quat::from_axis_angle([0., 1., 0.], yaw as f32));
        (rotation, scale)
    }

    fn draw(&mut self) -> native::Result<bool> {
        let now = Instant::now();
        let dt = (now - self.tick).as_secs_f32().min(0.25);
        self.tick = now;
        let previous = self.shape_frame().visible;
        let (rotation, scale) = self.advance_view(dt);
        let shape = self.shape_frame();
        let window = self.window.as_ref().unwrap();
        let gpu = self.gpu.as_mut().unwrap();
        let size = window.inner_size();
        if self.configured_size != size || self.configured_vsync != self.vsync {
            gpu.configure(size.width, size.height, self.vsync)?;
            self.configured_size = size;
            self.configured_vsync = self.vsync;
        }
        let logical = size.to_logical::<f32>(window.scale_factor());
        let loading = (shape.visible != previous).then(Instant::now);
        let vertices = make_vertices(
            &mut self.hud,
            Language::current(),
            window.scale_factor() as f32,
            logical.width,
            logical.height,
            rotation,
            (INITIAL_YAW - self.yaw) as f32,
            scale,
            gpu.vsync(),
            self.antialias,
            self.spin,
            self.reverse,
            self.speed,
            shape,
            self.settings,
            self.speed_input.as_deref(),
            self.fps,
        )?;
        if let Some(start) = loading {
            // 首次解析并生成精细地图的耗时不占用淡入时间
            self.tick += start.elapsed();
        }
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

    fn drag_model(&mut self, from: (f32, f32), to: (f32, f32), size: LogicalSize<f32>) {
        self.reset = None;
        if self.shape.is_globe() {
            self.zoom.drag(from, to, size, self.pitch);
        } else {
            self.yaw =
                (self.yaw + f64::from((to.0 - from.0) * 0.01)).rem_euclid(std::f64::consts::TAU);
            self.pitch =
                (self.pitch + f64::from(to.1 - from.1) * 0.01).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        }
    }

    fn scroll(
        &mut self,
        delta: MouseScrollDelta,
        scale_factor: f64,
        size: LogicalSize<f32>,
    ) -> bool {
        if !self.shape.is_globe()
            || self.speed_drag
            || self
                .cursor
                .is_some_and(|(x, y)| self.settings.covers(x, y, size.width, size.height))
            || !self.zoom.scroll(delta, scale_factor)
        {
            return false;
        }
        self.reset = None;
        self.zoom.anchor_at(self.cursor, size, self.pitch);
        true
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
                self.reset = None;
                self.drag = Some((x, y));
                return;
            }
            SettingsView::ShapeMenu => {
                if let Some(shape) = ShapeMenuLayout::new(size.width, size.height).shape_at(x, y) {
                    self.select_shape(shape);
                }
                self.settings = SettingsView::Expanded;
                return;
            }
            SettingsView::Expanded => (),
        }
        let row = |n| panel_row_y(top, n);
        let in_panel = (left..=left + PANEL_W).contains(&x);
        let [vsync, aa, spin, reverse] = panel_toggles(left, top);
        if in_panel && (row(0)..=row(0) + 22.).contains(&y) {
            self.settings = SettingsView::ShapeMenu;
            self.speed_input = None;
        } else if vsync.contains(x, y) {
            self.vsync = !self.vsync;
        } else if aa.contains(x, y) {
            self.antialias = !self.antialias;
        } else if spin.contains(x, y) {
            self.spin = !self.spin;
        } else if reverse.contains(x, y) {
            self.reverse = !self.reverse;
        } else if in_panel && (row(4)..row(4) + 18.).contains(&y) {
            self.speed_input = Some(format!("{:.2}", self.speed));
        } else if in_panel && (row(4) + 18. ..=row(4) + 26.).contains(&y) {
            self.speed_input = None;
            self.speed_drag = true;
            self.speed = speed_from_x(x, left + 24., PANEL_W - 24.);
        } else if reset.contains(x, y) {
            self.reset_view();
        } else {
            self.reset = None;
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
        let scale_factor = window.scale_factor();
        let logical = size.to_logical::<f32>(scale_factor);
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
                    && window.fullscreen().is_none()
                    && self.started.elapsed() >= Duration::from_millis(400)
                    && ((p.x - x).abs() > 2 || (p.y - y).abs() > 2)
                {
                    self.moved = true;
                    placement::mark_window_moved(std::process::id());
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(scale_factor);
                self.cursor = Some((p.x, p.y));
                if self.speed_drag {
                    self.speed = speed_from_x(p.x, panel_left(logical.width) + 24., PANEL_W - 24.);
                } else if let Some((x, y)) = self.drag {
                    self.drag_model((x, y), (p.x, p.y), logical);
                    self.drag = self.cursor;
                }
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseWheel { delta, .. } => {
                if self.scroll(delta, scale_factor, logical) {
                    self.window.as_ref().unwrap().request_redraw();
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
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed
                && !event.repeat
                && event.logical_key == Key::Named(NamedKey::F11) =>
            {
                let mode = window
                    .fullscreen()
                    .is_none()
                    .then_some(Fullscreen::Borderless(None));
                window.set_fullscreen(mode);
                window.request_redraw();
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
    antialias: bool,
    wanted: Option<native::Adapter>,
) -> Result<(), String> {
    let events = language_windows::render_event_loop().map_err(|e| e.to_string())?;
    let mut app = RenderWindowApp::new(backend, (width, height), vsync, antialias);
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

    // 从后端实际收到的旋转读取地轴和经度，同时检测横滚和翻过极点的情况
    fn globe_view_angles(rotation: Quat) -> (f32, f32) {
        let [x, y, z, w]: [f32; 4] = rotation.into();
        assert!((2. * (x * y - w * z)).abs() < 1e-5, "地轴发生横滚");
        let pitch = (2. * (y * z + w * x)).atan2(1. - 2. * (x * x + z * z));
        let yaw = (2. * (x * z + w * y)).atan2(1. - 2. * (y * y + z * z));
        (yaw, pitch)
    }

    #[test]
    fn rapid_shape_changes_retarget_the_visible_fade() {
        let mut app = RenderWindowApp::new(Backend::Software, (640, 360), false, true);
        app.shape = Shape::GlobeMap1;
        app.zoom.scroll(MouseScrollDelta::LineDelta(0., 8.), 1.);
        app.zoom.advance(1.);
        app.select_shape(Shape::Triangle);
        assert_eq!(app.advance_view(0.04).1, 4.);
        let outgoing = app.shape_frame();
        assert!(outgoing.visible == Shape::GlobeMap1 && outgoing.selected == Shape::Triangle);
        assert!(outgoing.opacity > 0. && outgoing.opacity < 1.);

        app.select_shape(Shape::Square);
        assert_eq!(app.shape_frame().opacity, outgoing.opacity);
        assert_eq!(app.advance_view(0.07).1, 1.);
        let incoming = app.shape_frame();
        assert!(
            incoming.visible == Shape::Square && incoming.opacity > 0. && incoming.opacity < 1.
        );
        app.select_shape(Shape::Cube);
        app.select_shape(Shape::Square);
        app.advance_view(0.03);
        assert!(
            app.shape_frame().visible == Shape::Square
                && app.shape_frame().opacity > incoming.opacity
        );
        app.advance_view(0.2);
        assert_eq!(app.shape_frame().opacity, 1.);
        app.select_shape(Shape::Square);
        assert!(app.fade.is_none());
    }

    #[test]
    fn reset_takes_the_short_rotation_and_reverses_zoom_in_octaves() {
        let size = LogicalSize::new(640., 360.);
        let mut app = RenderWindowApp::new(Backend::Software, (640, 360), false, true);
        app.shape = Shape::GlobeMap4;
        app.yaw = INITIAL_YAW + std::f64::consts::TAU - 0.4;
        app.pitch = -0.3;
        app.drag_model((10., 10.), (70., 60.), size); // 地球额外偏航 0.6、俯仰 0.5
        app.cursor = Some((320., 180.));
        assert!(app.scroll(MouseScrollDelta::LineDelta(0., 40.), 1., size));
        app.zoom.advance(1.);
        app.reset_view();
        let (rotation, scale) = app.advance_view(0.16);
        let (yaw, pitch) = globe_view_angles(rotation);
        assert!((yaw - (INITIAL_YAW + 0.1) as f32).abs() < 1e-5);
        assert!((pitch - ((INITIAL_PITCH + 0.2) * 0.5) as f32).abs() < 1e-5);
        assert!((app.yaw - (INITIAL_YAW - 0.2)).abs() < 1e-5);
        assert!((scale - 32.).abs() < 1e-4, "1024× 到 1× 的中间应为 32×");
        app.reset_view(); // 重复点击不会从头计时
        let (rotation, scale) = app.advance_view(0.16);
        let (yaw, pitch) = globe_view_angles(rotation);
        assert!(
            (yaw - INITIAL_YAW as f32).abs() < 1e-5 && (pitch - INITIAL_PITCH as f32).abs() < 1e-5
        );
        assert_eq!(scale, 1.);
        app.advance_view(1. / 60.);
        assert!(
            (globe_view_angles(app.advance_view(0.).0).0 - yaw).abs() > 1e-4,
            "应恢复自转"
        );
    }

    #[test]
    fn dragging_and_scrolling_take_over_a_reset_at_the_current_pose() {
        let size = LogicalSize::new(640., 360.);
        let mut app = RenderWindowApp::new(Backend::Software, (640, 360), false, true);
        app.shape = Shape::GlobeMap2;
        app.spin = false;
        app.cursor = Some((320., 180.));
        let wheel = MouseScrollDelta::LineDelta(0., 4.);
        for drag in [true, false] {
            assert!(app.scroll(wheel, 1., size));
            app.advance_view(1.);
            app.reset_view();
            let (rotation, midway) = app.advance_view(0.1);
            assert!(midway > 1.);
            if drag {
                app.drag_model((320., 180.), (332., 180.), size);
                let (next, zoom) = app.advance_view(0.4);
                assert_eq!(zoom, midway);
                assert!((globe_view_angles(next).0 - globe_view_angles(rotation).0).abs() > 0.01);
            } else {
                assert!(app.scroll(wheel, 1., size));
                assert!((app.advance_view(1.).1 - 2. * midway).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn vertical_globe_drag_stops_at_the_limit_and_reverses_immediately() {
        let size = LogicalSize::new(640., 360.);
        let pitch = |app: &mut RenderWindowApp| globe_view_angles(app.advance_view(0.).0).1;
        for shape in [
            Shape::GlobeMap1,
            Shape::GlobeMap2,
            Shape::GlobeMap3,
            Shape::GlobeMap4,
        ] {
            for dir in [-1., 1.] {
                let mut app = RenderWindowApp::new(Backend::Software, (640, 360), false, true);
                app.spin = false;
                app.shape = shape;
                for _ in 0..25 {
                    app.drag_model((320., 180.), (320., 180. + dir * 20.), size);
                    let angle = pitch(&mut app);
                    assert!(angle.abs() <= 1.4001, "地球竖直拖拽越界：{angle} rad");
                }
                assert!((pitch(&mut app) - dir * 1.4).abs() < 0.0001);
                app.drag_model((320., 180.), (320., 180. - dir * 5.), size);
                assert!(dir * pitch(&mut app) < 1.399, "反向拖拽未立即离开边界");
            }
        }
    }

    #[test]
    fn fast_drag_outside_the_globe_stops_at_either_limit_and_still_allows_horizontal_turns() {
        let size = LogicalSize::new(1200., 900.);
        for dir in [-1., 1.] {
            let mut app = RenderWindowApp::new(Backend::Software, (1200, 900), false, true);
            app.shape = Shape::GlobeMap1;
            app.spin = false;
            let start = (10., 450. - dir * 400.);
            let end = (10., 450. + dir * 400.);
            app.drag_model(start, end, size); // 单个事件的位移足以绕过一整圈
            let (mut last_yaw, pitch) = globe_view_angles(app.advance_view(0.).0);
            assert!((pitch - dir * 1.4).abs() < 1e-5);
            let mut turn = 0.;
            for _ in 0..60 {
                app.drag_model((600., 450.), (615., 450.), size);
                let (yaw, pitch) = globe_view_angles(app.advance_view(0.).0);
                let step = yaw - last_yaw;
                turn += step.sin().atan2(step.cos());
                last_yaw = yaw;
                assert!((pitch - dir * 1.4).abs() < 1e-5);
            }
            assert!(turn > std::f32::consts::TAU, "到达边界后仍可横向转过一整圈");
            app.drag_model(end, (end.0, end.1 - dir * 2.), size);
            assert!(dir * globe_view_angles(app.advance_view(0.).0).1 < 1.399);
        }
    }

    #[test]
    fn zoom_near_either_pole_respects_the_drag_limit_throughout_the_animation() {
        let size = LogicalSize::new(640., 360.);
        for dir in [-1., 1.] {
            let mut app = RenderWindowApp::new(Backend::Software, (640, 360), false, true);
            app.shape = Shape::GlobeMap4;
            app.pitch = f64::from(dir) * 1.35;
            app.cursor = Some((320., 180. - dir * 70.));
            assert!(app.scroll(MouseScrollDelta::LineDelta(0., 40.), 1., size));
            for _ in 0..120 {
                let (rotation, _) = app.advance_view(1. / 60.);
                let pitch = globe_view_angles(rotation).1;
                assert!((1.3499..=1.4001).contains(&(dir * pitch)));
                if !app.zoom.moving() {
                    break;
                }
            }
            assert_eq!(app.zoom.factor(app.shape), MAX_GLOBE_ZOOM);
            let pitch = globe_view_angles(app.advance_view(0.).0).1;
            assert!((pitch - dir * 1.4).abs() < 1e-5);
            app.drag_model((320., 180.), (320., 180. - dir * 100.), size);
            assert!(dir * globe_view_angles(app.advance_view(0.).0).1 < 1.3999);
        }
    }

    #[test]
    fn off_center_landmark_stays_under_the_mouse_at_max_zoom_and_during_drag() {
        let size = LogicalSize::new(640., 360.);
        let mut app = RenderWindowApp::new(Backend::Software, (640, 360), false, true);
        app.shape = Shape::GlobeMap4;
        app.pitch = -0.12;
        app.yaw = 0.18;
        // 用正向投影跟踪一个偏离窗口中心的固定地标，独立验证鼠标射线的反投影
        let project = |(rotation, zoom): (Quat, f32)| {
            let [i, j, k, w]: [f32; 4] = rotation.into();
            let (x, y, z) = (0.48, 0.36, 0.8);
            let (tx, ty, tz) = (
                2. * (j * z - k * y),
                2. * (k * x - i * z),
                2. * (i * y - j * x),
            );
            let [x, y, z] = [
                x + w * tx + j * tz - k * ty,
                y + w * ty + k * tx - i * tz,
                z + w * tz + i * ty - j * tx,
            ];
            let r = 3. * native::View::model_radius(size.width, size.height) * zoom / (3. - z);
            (size.width * 0.5 + x * r, size.height * 0.5 - y * r)
        };
        let distance = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
        let cursor = project(app.advance_view(0.));
        app.cursor = Some(cursor);
        assert!(app.scroll(MouseScrollDelta::LineDelta(0., 40.), 1., size));
        for _ in 0..120 {
            let view = app.advance_view(1. / 60.);
            assert!(distance(project(view), cursor) < 0.2);
            if !app.zoom.moving() {
                break;
            }
        }
        assert_eq!(app.zoom.factor(app.shape), 1024.);
        let moved = (cursor.0 - 40., cursor.1 + 12.);
        app.drag = Some(cursor);
        app.drag_model(cursor, moved, size);
        assert!(distance(project(app.advance_view(1. / 60.)), moved) < 0.2);
        app.drag = None;
        let drift = distance(project(app.advance_view(1. / 60.)), moved);
        assert!(
            (0.01..1.).contains(&drift),
            "恢复自转后地标移动了 {drift} 像素"
        );
    }

    #[test]
    fn globe_zoom_is_smooth_across_frame_rates_and_wheel_types() {
        let shape = Shape::GlobeMap4;
        let mut wheel = GlobeZoom::default();
        let mut touchpad = GlobeZoom::default();
        wheel.scroll(MouseScrollDelta::LineDelta(0., 4.), 1.);
        for _ in 0..16 {
            // 200% DPI 下的 20 个物理像素等于四分之一格滚轮
            touchpad.scroll(
                MouseScrollDelta::PixelDelta(PhysicalPosition::new(0., 20.)),
                2.,
            );
        }
        assert_eq!(wheel.factor(shape), 1.);
        let mut previous = 1.;
        for _ in 0..12 {
            wheel.advance(1. / 60.);
            let scale = wheel.factor(shape);
            assert!(previous < scale && scale < 2.);
            previous = scale;
        }
        touchpad.advance(0.2);
        assert!((wheel.factor(shape) - touchpad.factor(shape)).abs() < 0.00001);
        for (steps, limit) in [(100., MAX_GLOBE_ZOOM), (-100., 0.5)] {
            assert!(wheel.scroll(MouseScrollDelta::LineDelta(0., steps), 1.));
            assert!(!wheel.scroll(MouseScrollDelta::LineDelta(0., steps), 1.));
            wheel.advance(1.);
            assert_eq!(wheel.factor(shape), limit);
        }
    }

    #[test]
    fn wheel_applies_only_to_globes_and_reset_cancels_pending_zoom() {
        let size = LogicalSize::new(400., 300.);
        let mut app = RenderWindowApp::new(Backend::Software, (400, 300), false, true);
        let up = MouseScrollDelta::LineDelta(0., 4.);
        app.cursor = Some((100., 180.));
        assert!(!app.scroll(up, 1., size));
        app.shape = Shape::GlobeMap1;
        assert!(app.scroll(up, 1., size));
        app.zoom.advance(1.);
        for globe in [
            Shape::GlobeMap1,
            Shape::GlobeMap2,
            Shape::GlobeMap3,
            Shape::GlobeMap4,
        ] {
            assert_eq!(app.zoom.factor(globe), 2.);
        }
        assert_eq!(app.zoom.factor(Shape::Geodesic2), 1.);

        app.shape = Shape::GlobeMap4;
        app.cursor = Some((330., 271.));
        assert!(!app.scroll(up, 1., size)); // 隐藏设置时的展开按钮
        app.click(330., 271., size);
        app.cursor = Some((230., 160.));
        assert!(!app.scroll(up, 1., size)); // 展开的设置面板
        app.click(230., 135., size);
        app.cursor = Some((40., 20.));
        assert!(!app.scroll(up, 1., size)); // 形状菜单
        app.click(100., 180., size); // 关闭菜单
        app.cursor = Some((100., 180.));
        assert!(app.scroll(up, 1., size));
        app.zoom.advance(1. / 60.);
        let before_reset = app.zoom.factor(app.shape);
        app.click(230., 271., size); // 在缩放途中重置
        assert_eq!(app.zoom.factor(app.shape), before_reset);
        assert!(!app.zoom.moving());
        let middle = app.advance_view(0.12).1;
        assert!(1. < middle && middle < before_reset);
        assert_eq!(app.advance_view(0.3).1, 1.);
    }

    #[test]
    fn settings_toggle_preserves_values_and_releases_hidden_controls() {
        let mut app = RenderWindowApp::new(Backend::Software, (400, 300), false, true);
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
        assert!(app.antialias);
        app.click(230., 179., size); // 仅切换本窗口的抗锯齿
        assert!(!app.antialias && app.vsync);
        reset(&mut app);
        assert_eq!(app.yaw, 0.);
        app.advance_view(0.35);
        assert_eq!(app.yaw, INITIAL_YAW);
        app.click(230., 237., size); // 转速输入框
        assert!(app.speed_input.is_some());
        toggle(&mut app);
        assert!(app.settings == SettingsView::Hidden && app.speed_input.is_none());
        app.click(230., 160., size);
        assert!(app.vsync && app.drag.is_some());
        app.click(230., 179., size);
        assert!(!app.antialias);
        toggle(&mut app);
        app.click(230., 179., size);
        assert!(app.antialias && app.vsync);

        // 在原尺寸下展开菜单，缩小窗口后再点击最后一个形状
        app.click(900., 410., LogicalSize::new(1024., 576.));
        assert!(app.settings == SettingsView::ShapeMenu);
        app.click(330., 69., size);
        assert!(app.settings == SettingsView::Expanded && app.shape == Shape::GlobeMap4);
        app.click(230., 135., size);
        toggle(&mut app);
        assert!(app.settings == SettingsView::Hidden);
        toggle(&mut app);
        assert!(app.settings == SettingsView::Expanded && app.shape == Shape::GlobeMap4);
    }
}
