use super::{CLEAR, Mesh, Result, Surface, SurfaceSize, Vertex, View};
use crate::i18n::text;
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{Dwm::DwmFlush, Gdi::*},
};

pub(super) struct Software {
    hwnd: HWND,
    frame: Frame,
    sync: Option<bool>,
}

impl Software {
    pub(super) fn new(hwnd: HWND, w: u32, h: u32, sync: bool) -> Result<Self> {
        Ok(Self {
            hwnd,
            frame: Frame::new(w, h)?,
            sync: Some(sync),
        })
    }
}

impl Surface for Software {
    fn configure(&mut self, w: u32, h: u32, sync: bool) -> Result<()> {
        if self.frame.size != SurfaceSize::new(w, h) {
            self.frame = Frame::new(w, h)?;
        }
        self.sync = Some(sync);
        Ok(())
    }

    fn draw(&mut self, mesh: &Mesh) -> Result<bool> {
        self.frame.draw_mesh(mesh);
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            if dc.is_invalid() {
                return Err(text!(error.software_dc).into());
            }
            let result = self.frame.blit(dc);
            ReleaseDC(Some(self.hwnd), dc);
            result?;
            if self.sync == Some(true) && DwmFlush().is_err() {
                self.sync = None;
            }
        }
        Ok(true)
    }

    fn vsync(&self) -> Option<bool> {
        self.sync
    }
}

struct Frame {
    size: SurfaceSize,
    pixels: Vec<u32>,
}

#[derive(Clone, Copy)]
struct RasterVertex {
    position: [f32; 2],
    color: [f32; 4],
    edge: [f32; 2],
}

// 只有 Software 使用此顶点阶段；所有硬件后端接收原始模型端点与相机参数
fn project(v: Vertex, view: View) -> RasterVertex {
    let [sx, sy, r, aa_pixel] = view.viewport;
    let [x, y, _, style] = v.position;
    if style == 0. {
        return RasterVertex {
            position: [x * sx - 1., 1. - y * sy],
            color: v.color,
            edge: [0., 1.],
        };
    }
    let [qx, qy, qz, qw] = view.rotation;
    let rotate = |[x, y, z, _]: [f32; 4]| {
        let (tx, ty, tz) = (
            2. * (qy * z - qz * y),
            2. * (qz * x - qx * z),
            2. * (qx * y - qy * x),
        );
        [
            x + qw * tx + qy * tz - qz * ty,
            y + qw * ty + qz * tx - qx * tz,
            z + qw * tz + qx * ty - qy * tx,
        ]
    };
    let (a, b) = (rotate(v.position), rotate(v.other));
    let z = 0.5 * (a[2] + b[2]);
    let shade = if style < 0. {
        0.3 + 0.7 * ((z + 1.) * 0.5).clamp(0., 1.)
    } else {
        (0.2 + style * z).clamp(0., 1.)
    };
    let mut edge = [0., 1.];
    let position = if style > 0. && a[2].min(b[2]) <= 0. {
        [2., 2.]
    } else {
        let (ka, kb) = (3. * r / (3. - a[2]), 3. * r / (3. - b[2]));
        let (x, y) = (a[0] * ka, a[1] * ka);
        let (dx, dy) = (b[0] * kb - x, b[1] * kb - y);
        let len = (dx * dx + dy * dy).sqrt().max(0.0001);
        let (nx, ny) = (-dy / len, dx / len);
        let band = aa_pixel * (nx.abs() + ny.abs());
        let radius = 1. + 0.5 * band;
        if band > 0. {
            let limit = radius / band;
            edge = [(2. * v.color[0] - 1.) * limit, limit];
        }
        let offset = v.other[3] * radius;
        [(x + nx * offset) * sx, (y + ny * offset) * sy]
    };
    RasterVertex {
        position,
        color: [shade, shade, shade, v.color[3]],
        edge,
    }
}

impl Frame {
    fn new(w: u32, h: u32) -> Result<Self> {
        if w == 0 || h == 0 || w > i32::MAX as u32 || h > i32::MAX as u32 {
            return Err(text!(error.software_size).into());
        }
        let len = (w as usize)
            .checked_mul(h as usize)
            .ok_or_else(|| text!(error.software_buffer))?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len)?;
        pixels.resize(len, pack(CLEAR));
        Ok(Self {
            size: SurfaceSize::new(w, h),
            pixels,
        })
    }

    fn blit(&self, dc: HDC) -> Result<()> {
        let w = self.size.width as i32;
        let h = self.size.height as i32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let lines = StretchDIBits(
                dc,
                0,
                0,
                w,
                h,
                0,
                0,
                w,
                h,
                Some(self.pixels.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            // 如果窗口完全不可见（例如隐藏的探测窗口），复制的扫描行数可以为零
            if lines > 0 || (lines == 0 && GetClipBox(dc, &mut RECT::default()) == NULLREGION) {
                Ok(())
            } else {
                Err(text!(error.software_present).into())
            }
        }
    }

    fn draw_mesh(&mut self, mesh: &Mesh) {
        self.pixels.fill(pack(CLEAR));
        for tri in mesh.vertices.as_chunks::<3>().0 {
            self.triangle(tri.map(|v| project(v, mesh.view)));
        }
    }
    #[cfg(test)]
    fn rasterize(&mut self, vertices: &[RasterVertex]) {
        self.pixels.fill(pack(CLEAR));
        for &triangle in vertices.as_chunks::<3>().0 {
            self.triangle(triangle);
        }
    }

    fn triangle(&mut self, mut v: [RasterVertex; 3]) {
        let w = self.size.width as usize;
        let h = self.size.height as usize;
        // 将顶点对齐到同一套亚像素网格，使相邻三角形在公共边上的覆盖一致
        let snap = |x: f64| (x * 256.).round() / 256.;
        let mut p = v.map(|v| {
            [
                snap((1. + f64::from(v.position[0])) * 0.5 * w as f64),
                snap((1. - f64::from(v.position[1])) * 0.5 * h as f64),
            ]
        });
        let area = Edge::new(p[0], p[1]).at(p[2][0], p[2][1]);
        if !area.is_finite() || area == 0. {
            return;
        }
        if area < 0. {
            p.swap(1, 2);
            v.swap(1, 2);
        }
        let bounds = |axis: usize, limit: usize| {
            let [a, b, c] = p.map(|p| p[axis]);
            let lo = a.min(b).min(c).floor().clamp(0., limit as f64) as usize;
            let hi = a.max(b).max(c).ceil().clamp(0., limit as f64) as usize;
            lo..hi
        };
        let xs = bounds(0, w);
        let ys = bounds(1, h);
        if xs.is_empty() || ys.is_empty() {
            return;
        }
        let edges = [
            Edge::new(p[1], p[2]),
            Edge::new(p[2], p[0]),
            Edge::new(p[0], p[1]),
        ];
        let mut row = edges.map(|e| e.at(xs.start as f64 + 0.5, ys.start as f64 + 0.5));
        let solid =
            (v[0].color == v[1].color && v[0].color == v[2].color).then(|| pack(v[0].color));
        let inv_area = 1. / area.abs();
        let smooth_line = v[0].edge[0] != 0.;
        for y in ys {
            let mut weights = row;
            for dst in &mut self.pixels[y * w + xs.start..y * w + xs.end] {
                if (0..3).all(|i| edges[i].covers(weights[i])) {
                    let mut src = solid.unwrap_or_else(|| {
                        pack(std::array::from_fn(|i| {
                            ((weights[0] * f64::from(v[0].color[i])
                                + weights[1] * f64::from(v[1].color[i])
                                + weights[2] * f64::from(v[2].color[i]))
                                * inv_area) as f32
                        }))
                    });
                    if smooth_line {
                        // 三个顶点的过渡带等宽，只需插值到线中心的有符号距离
                        let across = (weights[0] * f64::from(v[0].edge[0])
                            + weights[1] * f64::from(v[1].edge[0])
                            + weights[2] * f64::from(v[2].edge[0]))
                            * inv_area;
                        let coverage = (v[0].edge[1] - across.abs() as f32).clamp(0., 1.);
                        let alpha = ((src >> 24) as f32 * coverage).round() as u32;
                        src = (src & 0x00ff_ffff) | (alpha << 24);
                    }
                    *dst = over(src, *dst);
                }
                for i in 0..3 {
                    weights[i] += edges[i].step_x;
                }
            }
            for i in 0..3 {
                row[i] += edges[i].step_y;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    step_x: f64,
    step_y: f64,
    offset: f64,
    top_left: bool,
}

impl Edge {
    fn new(a: [f64; 2], b: [f64; 2]) -> Self {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        Self {
            step_x: -dy,
            step_y: dx,
            offset: a[0] * b[1] - a[1] * b[0],
            top_left: dy < 0. || (dy == 0. && dx > 0.),
        }
    }
    fn at(self, x: f64, y: f64) -> f64 {
        self.step_x * x + self.step_y * y + self.offset
    }
    fn covers(self, value: f64) -> bool {
        value > 0. || (value == 0. && self.top_left)
    }
}

fn pack(color: [f32; 4]) -> u32 {
    let [r, g, b, a] = color.map(|v| (v.clamp(0., 1.) * 255.).round() as u8);
    u32::from_le_bytes([b, g, r, a])
}

fn over(src: u32, dst: u32) -> u32 {
    let alpha = src >> 24;
    match alpha {
        255 => src,
        0 => dst,
        _ => {
            let mix = |shift: u32| {
                ((((src >> shift) & 255) * alpha + ((dst >> shift) & 255) * (255 - alpha) + 127)
                    / 255)
                    << shift
            };
            0xff00_0000 | mix(16) | mix(8) | mix(0)
        }
    }
}

#[cfg(test)]
#[path = "../../tests/native/software.rs"]
mod tests;
