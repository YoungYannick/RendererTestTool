use super::{CLEAR, Result, Surface, SurfaceSize, Vertex};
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

    fn draw(&mut self, vertices: &[Vertex]) -> Result<bool> {
        self.frame.rasterize(vertices);
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            if dc.is_invalid() {
                return Err("Cannot acquire software window DC".into());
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

impl Frame {
    fn new(w: u32, h: u32) -> Result<Self> {
        if w == 0 || h == 0 || w > i32::MAX as u32 || h > i32::MAX as u32 {
            return Err("Invalid software framebuffer dimensions".into());
        }
        let len = (w as usize)
            .checked_mul(h as usize)
            .ok_or("Software framebuffer too large")?;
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
            // An entirely clipped (e.g. hidden probe) window can copy zero scanlines.
            if lines > 0 || (lines == 0 && GetClipBox(dc, &mut RECT::default()) == NULLREGION) {
                Ok(())
            } else {
                Err("GDI could not present the software framebuffer".into())
            }
        }
    }

    fn rasterize(&mut self, vertices: &[Vertex]) {
        self.pixels.fill(pack(CLEAR));
        for &triangle in vertices.as_chunks::<3>().0 {
            self.triangle(triangle);
        }
    }

    fn triangle(&mut self, mut v: [Vertex; 3]) {
        let w = self.size.width as usize;
        let h = self.size.height as usize;
        // Snap to a common subpixel grid so adjacent triangles agree on shared edges.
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
        for y in ys {
            let mut weights = row;
            for dst in &mut self.pixels[y * w + xs.start..y * w + xs.end] {
                if (0..3).all(|i| edges[i].covers(weights[i])) {
                    let src = solid.unwrap_or_else(|| {
                        pack(std::array::from_fn(|i| {
                            ((weights[0] * f64::from(v[0].color[i])
                                + weights[1] * f64::from(v[1].color[i])
                                + weights[2] * f64::from(v[2].color[i]))
                                * inv_area) as f32
                        }))
                    });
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
