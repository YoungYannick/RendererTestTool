use super::{INITIAL_PITCH, INITIAL_YAW, RenderWindowApp, Shape, ShapeFrame};
use std::f64::consts::{PI, TAU};

const FADE_OUT: f32 = 0.08;
const FADE_IN: f32 = 0.14;
const RESET_TIME: f32 = 0.32;

fn ease(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

pub(super) struct ShapeFade {
    visible: Shape,
    level: f32,
}

pub(super) struct ViewReset {
    elapsed: f32,
    yaw: f64,
    pitch: f64,
    globe_yaw: f64,
    globe_pitch: f64,
    log_zoom: f32,
}

impl RenderWindowApp {
    pub(super) fn select_shape(&mut self, shape: Shape) {
        if self.shape != shape {
            self.fade.get_or_insert(ShapeFade {
                visible: self.shape,
                level: 1.,
            });
            self.shape = shape;
            self.tick = std::time::Instant::now();
        }
    }

    pub(super) fn advance_fade(&mut self, mut dt: f32) {
        let Some(fade) = &mut self.fade else { return };
        if fade.visible != self.shape {
            let left = fade.level * FADE_OUT;
            if dt < left {
                fade.level -= dt / FADE_OUT;
                return;
            }
            // 淡出完才换模型，连续选择时只载入最后一次选中的图形
            fade.visible = self.shape;
            fade.level = 0.;
            dt -= left;
        }
        fade.level = (fade.level + dt / FADE_IN).min(1.);
        if fade.level == 1. {
            self.fade = None;
        }
    }

    pub(super) fn shape_frame(&self) -> ShapeFrame {
        self.fade.as_ref().map_or_else(
            || self.shape.into(),
            |fade| ShapeFrame {
                selected: self.shape,
                visible: fade.visible,
                opacity: ease(fade.level),
            },
        )
    }

    pub(super) fn reset_view(&mut self) {
        if self.reset.is_some() {
            return;
        }
        // 基础视角和地球实际视角各走最短路径，跨过 ±180° 时也不会绕一整圈
        let from_home = |yaw: f64| (yaw - INITIAL_YAW + PI).rem_euclid(TAU) - PI;
        let (globe_yaw, globe_pitch) = self.zoom.angles(self.yaw, self.pitch);
        self.tick = std::time::Instant::now();
        self.reset = Some(ViewReset {
            elapsed: 0.,
            yaw: from_home(self.yaw),
            pitch: self.pitch - INITIAL_PITCH,
            globe_yaw: from_home(globe_yaw),
            globe_pitch: globe_pitch - INITIAL_PITCH,
            log_zoom: self.zoom.stop_scroll(),
        });
    }

    pub(super) fn advance_reset(&mut self, dt: f32) -> bool {
        let Some(reset) = &mut self.reset else {
            return false;
        };
        reset.elapsed = (reset.elapsed + dt).min(RESET_TIME);
        let left = f64::from(ease(1. - reset.elapsed / RESET_TIME));
        self.yaw = INITIAL_YAW + reset.yaw * left;
        self.pitch = INITIAL_PITCH + reset.pitch * left;
        self.zoom.set_reset_pose(
            (reset.globe_yaw - reset.yaw) * left,
            (reset.globe_pitch - reset.pitch) * left,
            reset.log_zoom * left as f32,
        );
        if reset.elapsed == RESET_TIME {
            self.reset = None;
        }
        true
    }
}
