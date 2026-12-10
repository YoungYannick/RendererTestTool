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
        // 两端的展开方向相反，color.r 单独标记同一条长边，供像素阶段计算覆盖率
        let point = |p: [f32; 3], q: [f32; 3], side: f32, across: f32| Self {
            position: [p[0], p[1], p[2], style],
            other: [q[0], q[1], q[2], side],
            color: [across, 1., 1., 1.],
        };
        let [a1, a2, b1, b2] = [
            point(a, b, 1., 1.),
            point(a, b, -1., 0.),
            point(b, a, -1., 1.),
            point(b, a, 1., 0.),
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

    // aa_pixel 为一个物理像素对应的逻辑宽度，0 表示保留原先的硬边
    pub(crate) fn new(rotation: [f32; 4], w: f32, h: f32, model_scale: f32, aa_pixel: f32) -> Self {
        Self {
            rotation,
            viewport: [
                2. / w,
                2. / h,
                Self::model_radius(w, h) * model_scale,
                aa_pixel,
            ],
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
    pub(in crate::native) fn check_model_lines(
        mut read: impl FnMut(&Mesh) -> Result<Vec<u8>>,
    ) -> Result<()> {
        let edge = Vertex::edge([0., 0., 0.], [1., 0., 0.], -1.);
        let mut mesh = Mesh {
            vertices: edge.as_slice().into(),
            view: View::new([0., 0., 0., 1.], 96., 64., 1., 1.),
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
        check_diagonal_aa(read)
    }

    fn check_diagonal_aa(mut read: impl FnMut(&Mesh) -> Result<Vec<u8>>) -> Result<()> {
        let edge = Vertex::edge([-1., -0.5, 0.], [1., 0.5, 0.], -1.);
        for dpi in [1., 2.] {
            let mut mesh = Mesh {
                vertices: edge.as_slice().into(),
                view: View::new([0., 0., 0., 1.], 96. / dpi, 64. / dpi, 1., 0.),
            };
            let hard = read(&mesh)?;
            mesh.view.viewport[3] = 1. / dpi;
            let smooth = read(&mesh)?;
            let bg = hard[0];
            let ink = *hard.iter().max().unwrap();
            assert!(ink > bg + 80);
            let mut error = [0.; 2];
            for y in 20..44 {
                for x in 32..64 {
                    // 以像素内 16×16 个采样点独立估算斜线的真实覆盖率
                    let mut inside = 0;
                    for j in 0..16 {
                        for i in 0..16 {
                            let px = x as f32 + (i as f32 + 0.5) / 16. - 48.;
                            let py = y as f32 + (j as f32 + 0.5) / 16. - 32.;
                            inside += i32::from((px + 2. * py).abs() <= 5_f32.sqrt() * dpi);
                        }
                    }
                    for (sum, image) in error.iter_mut().zip([&hard, &smooth]) {
                        let coverage =
                            (f32::from(image[y * 96 + x]) - f32::from(bg)) / f32::from(ink - bg);
                        *sum += (coverage - inside as f32 / 256.).abs();
                    }
                }
            }
            assert!(
                error[1] < error[0] * 0.5,
                "{dpi}× DPI 时的覆盖误差（关、开）：{error:?}"
            );
            mesh.view.viewport[3] = 0.;
            assert_eq!(read(&mesh)?, hard, "关闭后应逐像素恢复原画面");
        }
        Ok(())
    }
}
