use std::borrow::Cow;

// 三个 float4 对应所有后端相同的顶点声明 position.w 为 0 表示界面逻辑像素；
// 负数表示多面体边，正数表示地球线条的亮度 另一端和边的方向用于在顶点阶段展开线宽
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Vertex {
    pub position: [f32; 4],
    pub color: [f32; 4],
    pub other: [f32; 4],
}

impl Vertex {
    pub(crate) fn overlay([x, y]: [f32; 2], color: [f32; 4]) -> Self {
        Self {
            position: [x, y, 0., 0.],
            color,
            other: [0.; 4],
        }
    }
    pub(crate) fn edge(a: [f32; 3], b: [f32; 3], style: f32) -> [Self; 6] {
        let point = |p: [f32; 3], q: [f32; 3], side: f32| Self {
            position: [p[0], p[1], p[2], style],
            other: [q[0], q[1], q[2], side],
            color: [1.; 4],
        };
        let [a1, a2, b1, b2] = [
            point(a, b, 1.),
            point(a, b, -1.),
            point(b, a, -1.),
            point(b, a, 1.),
        ];
        [a1, b1, b2, a1, b2, a2]
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct View {
    pub rotation: [f32; 4],
    pub viewport: [f32; 4],
}
impl View {
    pub(crate) fn model_radius(w: f32, h: f32) -> f32 {
        w.min(h) * 0.32
    }

    pub(crate) fn new(rotation: [f32; 4], w: f32, h: f32, model_scale: f32) -> Self {
        Self {
            rotation,
            viewport: [2. / w, 2. / h, Self::model_radius(w, h) * model_scale, 0.],
        }
    }
}

pub(crate) struct Mesh<'a> {
    pub vertices: Cow<'a, [Vertex]>,
    pub view: View,
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::native::Result;

    // 两帧共用同一份三维顶点，只改相机常量 验证变换前后应被点亮和清空的两个互斥区域
    pub(in crate::native) fn check_quarter_turn(
        mut read: impl FnMut(&Mesh) -> Result<Vec<u8>>,
    ) -> Result<()> {
        let edge = Vertex::edge([0., 0., 0.], [1., 0., 0.], -1.);
        let mut mesh = Mesh {
            vertices: edge.as_slice().into(),
            view: View::new([0., 0., 0., 1.], 96., 64., 1.),
        };
        let horizontal = read(&mesh)?;
        let half = std::f32::consts::FRAC_1_SQRT_2;
        mesh.view.rotation = [0., 0., half, half];
        let vertical = read(&mesh)?;
        let count = |pixels: &[u8], x: usize, y: usize, w: usize, h: usize| {
            (y..y + h)
                .flat_map(|j| &pixels[j * 96 + x..j * 96 + x + w])
                .filter(|&&v| v > 90)
                .count()
        };
        assert!(
            count(&horizontal, 54, 29, 10, 6) >= 10 && count(&vertical, 54, 29, 10, 6) == 0,
            "旋转前的水平线没有正确绘制或清除"
        );
        assert!(
            count(&vertical, 45, 16, 6, 10) >= 10 && count(&horizontal, 45, 16, 6, 10) == 0,
            "旋转后的竖线没有出现在模型中心上方"
        );
        Ok(())
    }
}
