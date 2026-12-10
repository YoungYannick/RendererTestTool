use super::PITCH_LIMIT;
use crate::{native::View, scene::Shape};
use std::f64::consts::TAU;
use winit::{dpi::LogicalSize, event::MouseScrollDelta};

pub(crate) const MAX_GLOBE_ZOOM: f32 = 1024.;

#[derive(Default)]
pub(super) struct GlobeZoom {
    // 以 2 为底的对数：0 是原始大小，每滚四格翻倍或减半
    current: f32,
    target: f32,
    orbit: GlobeOrbit,
    anchor: Option<Anchor>,
}

struct Anchor {
    screen: [f64; 2],
    surface: [f64; 3],
    orbit: GlobeOrbit,
    base_pitch: f64,
}

// 地球的手动旋转独立于其他图形；合成初始倾角后再限制俯仰
#[derive(Clone, Copy, Default)]
struct GlobeOrbit {
    yaw_offset: f64,
    pitch_offset: f64,
}

impl GlobeOrbit {
    fn pitch(self, base_pitch: f64) -> f64 {
        (base_pitch + self.pitch_offset).clamp(-PITCH_LIMIT, PITCH_LIMIT)
    }

    fn turned(self, base_pitch: f64, yaw_delta: f64, pitch: f64) -> Self {
        Self {
            yaw_offset: (self.yaw_offset + yaw_delta).rem_euclid(TAU),
            pitch_offset: pitch.clamp(-PITCH_LIMIT, PITCH_LIMIT) - base_pitch,
        }
    }

    fn align(self, base_pitch: f64, [x, y, z]: [f64; 3], target: [f64; 3]) -> Self {
        // 撤销俯仰，绕地轴旋转只改变经度，地标的高度和纬线半径不变
        let (s, c) = self.pitch(base_pitch).sin_cos();
        let height = c * y + s * z;
        let depth = c * z - s * y;
        let radius = x.hypot(depth);
        let [tx, ty, tz] = target;
        let new_x = tx.clamp(-radius, radius);
        // 同一纬线上有两个可能的经度，选与拖动起点同侧的解，避免突然转到另一面
        let new_depth = ((radius - new_x) * (radius + new_x)).sqrt().copysign(depth);
        let yaw_delta = if radius > 1e-8 {
            new_x.atan2(new_depth) - x.atan2(depth)
        } else {
            0. // 极点没有经度
        };
        self.turned(
            base_pitch,
            yaw_delta,
            height.atan2(new_depth) - ty.atan2(tz),
        )
    }
}

fn screen_offset((x, y): (f32, f32), size: LogicalSize<f32>) -> [f64; 2] {
    let radius = f64::from(View::model_radius(size.width, size.height));
    [
        f64::from(x - size.width * 0.5) / radius,
        f64::from(size.height * 0.5 - y) / radius,
    ]
}

fn surface_at(screen: [f64; 2], scale: f32) -> Option<[f64; 3]> {
    let [x, y] = screen.map(|v| v / f64::from(scale));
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

    pub(super) fn anchor_at(
        &mut self,
        cursor: Option<(f32, f32)>,
        size: LogicalSize<f32>,
        base_pitch: f64,
    ) {
        self.anchor = cursor.and_then(|p| {
            let screen = screen_offset(p, size);
            Some(Anchor {
                screen,
                surface: surface_at(screen, self.current.exp2())?,
                orbit: self.orbit,
                base_pitch,
            })
        });
    }

    pub(super) fn moving(&self) -> bool {
        self.current != self.target
    }

    pub(super) fn stop_scroll(&mut self) -> f32 {
        self.anchor = None;
        self.target = self.current;
        self.current
    }

    pub(super) fn set_reset_pose(&mut self, yaw_offset: f64, pitch_offset: f64, log_zoom: f32) {
        self.orbit = GlobeOrbit {
            yaw_offset,
            pitch_offset,
        };
        self.current = log_zoom;
        self.target = log_zoom;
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
                self.orbit = a.orbit.align(a.base_pitch, a.surface, surface);
            } else {
                // 缩小时球缘可能越过鼠标，此后围绕球心缩小
                self.anchor = None;
            }
        }
        if !self.moving() {
            self.anchor = None;
        }
    }

    pub(super) fn drag(
        &mut self,
        from: (f32, f32),
        to: (f32, f32),
        size: LogicalSize<f32>,
        base_pitch: f64,
    ) {
        self.anchor = None;
        let scale = self.current.exp2();
        let point = |p| surface_at(screen_offset(p, size), scale);
        self.orbit = if let (Some(a), Some(b)) = (point(from), point(to)) {
            self.orbit.align(base_pitch, a, b)
        } else {
            let k = 0.01 / f64::from(scale.max(1.));
            self.orbit.turned(
                base_pitch,
                f64::from(to.0 - from.0) * k,
                self.orbit.pitch(base_pitch) + f64::from(to.1 - from.1) * k,
            )
        };
    }

    pub(super) fn angles(&self, yaw: f64, pitch: f64) -> (f64, f64) {
        (
            (yaw + self.orbit.yaw_offset).rem_euclid(TAU),
            self.orbit.pitch(pitch),
        )
    }

    pub(super) fn factor(&self, shape: Shape) -> f32 {
        if shape.is_globe() {
            self.current.exp2()
        } else {
            1.
        }
    }
}
