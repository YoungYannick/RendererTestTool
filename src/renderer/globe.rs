use crate::{
    native::View,
    scene::{Quat, Shape},
};
use winit::{dpi::LogicalSize, event::MouseScrollDelta};

pub(crate) const MAX_GLOBE_ZOOM: f32 = 1024.;

#[derive(Default)]
pub(super) struct GlobeZoom {
    // 以 2 为底的对数：0 是原始大小，每滚四格翻倍或减半
    current: f32,
    target: f32,
    orbit: Quat,
    anchor: Option<Anchor>,
}

struct Anchor {
    screen: [f32; 2],
    surface: [f32; 3],
    orbit: Quat,
}

fn screen_offset((x, y): (f32, f32), size: LogicalSize<f32>) -> [f32; 2] {
    let radius = View::model_radius(size.width, size.height);
    [
        (x - size.width * 0.5) / radius,
        (size.height * 0.5 - y) / radius,
    ]
}

fn surface_at(screen: [f32; 2], scale: f32) -> Option<[f32; 3]> {
    let [x, y] = screen.map(|v| v / scale);
    // 与着色器的透视投影互逆：从 (0,0,3) 穿过 (x,y,0) 的射线与单位球的近交点
    let d = 9. - 8. * (x * x + y * y);
    (d >= 0.).then(|| {
        let t = 8. / (9. + d.sqrt());
        [x * t, y * t, 3. * (1. - t)]
    })
}

impl GlobeZoom {
    pub(super) fn scroll(&mut self, delta: MouseScrollDelta, scale_factor: f64) -> bool {
        let steps = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => p.to_logical::<f32>(scale_factor).y / 40.,
        };
        if !steps.is_finite() {
            return false;
        }
        let target = (self.target + steps * 0.25).clamp(-1., MAX_GLOBE_ZOOM.log2());
        let changed = target != self.target;
        self.target = target;
        changed
    }

    pub(super) fn anchor_at(&mut self, cursor: Option<(f32, f32)>, size: LogicalSize<f32>) {
        self.anchor = cursor.and_then(|p| {
            let screen = screen_offset(p, size);
            Some(Anchor {
                screen,
                surface: surface_at(screen, self.current.exp2())?,
                orbit: self.orbit,
            })
        });
    }

    pub(super) fn moving(&self) -> bool {
        self.current != self.target
    }

    pub(super) fn advance(&mut self, dt: f32) {
        if !self.moving() {
            return;
        }
        self.current += (self.target - self.current) * -(-14. * dt).exp_m1();
        if (self.target - self.current).abs() < 0.0001 {
            self.current = self.target;
        }
        if let Some(a) = &self.anchor {
            if let Some(surface) = surface_at(a.screen, self.current.exp2()) {
                self.orbit = Quat::between_visible_points(a.surface, surface)
                    .multiply(a.orbit)
                    .normalized();
            } else {
                // 缩小时球缘可能越过鼠标，此后围绕球心缩小
                self.anchor = None;
            }
        }
        if !self.moving() {
            self.anchor = None;
        }
    }

    pub(super) fn drag(&mut self, from: (f32, f32), to: (f32, f32), size: LogicalSize<f32>) {
        self.anchor = None;
        let scale = self.current.exp2();
        let point = |p| surface_at(screen_offset(p, size), scale);
        let turn = if let (Some(a), Some(b)) = (point(from), point(to)) {
            Quat::between_visible_points(a, b)
        } else {
            let k = 0.01 / scale.max(1.);
            Quat::from_axis_angle([1., 0., 0.], (to.1 - from.1) * k)
                .multiply(Quat::from_axis_angle([0., 1., 0.], (to.0 - from.0) * k))
        };
        self.orbit = turn.multiply(self.orbit).normalized();
    }

    pub(super) fn rotation(&self, base: Quat) -> Quat {
        self.orbit.multiply(base)
    }

    pub(super) fn factor(&self, shape: Shape) -> f32 {
        if shape.is_globe() {
            self.current.exp2()
        } else {
            1.
        }
    }
}
