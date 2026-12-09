use crate::native::{Result, Vertex};
use windows::{Win32::Graphics::Gdi::*, core::w};

const EM_DIP: f32 = 15.0;

struct FontDc {
    dc: HDC,
    font: HFONT,
    previous: HGDIOBJ,
}

impl FontDc {
    fn new(pixel_height: i32) -> Result<Self> {
        unsafe {
            let mut this = Self {
                dc: CreateCompatibleDC(None),
                font: HFONT::default(),
                previous: HGDIOBJ::default(),
            };
            if this.dc.is_invalid() {
                return Err("Could not create the font device context".into());
            }
            this.font = CreateFontW(
                -pixel_height,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_ONLY_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Segoe UI"),
            );
            if this.font.is_invalid() {
                return Err("Could not create Segoe UI".into());
            }
            this.previous = SelectObject(this.dc, this.font.into());
            if this.previous.is_invalid() {
                return Err("Could not select Segoe UI".into());
            }
            Ok(this)
        }
    }
}

impl Drop for FontDc {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                SelectObject(self.dc, self.previous);
            }
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

struct Span {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    coverage: u8,
}
struct Glyph {
    advance: i32,
    spans: Vec<Span>,
}

impl Glyph {
    fn read(dc: HDC, ch: char) -> Result<Self> {
        let one = FIXED { value: 1, fract: 0 };
        let transform = MAT2 {
            eM11: one,
            eM22: one,
            ..Default::default()
        };
        let mut metrics = GLYPHMETRICS::default();
        let size = unsafe {
            GetGlyphOutlineW(
                dc,
                ch as u32,
                GGO_GRAY8_BITMAP,
                &mut metrics,
                0,
                None,
                &transform,
            )
        };
        if size == GDI_ERROR as u32 {
            return Err(format!("Cannot measure Segoe UI glyph {ch:?}").into());
        }
        let mut glyph = Self {
            advance: i32::from(metrics.gmCellIncX),
            spans: vec![],
        };
        if size == 0 {
            return Ok(glyph);
        }
        let mut bitmap = vec![0u8; size as usize];
        let read = unsafe {
            GetGlyphOutlineW(
                dc,
                ch as u32,
                GGO_GRAY8_BITMAP,
                &mut metrics,
                size,
                Some(bitmap.as_mut_ptr().cast()),
                &transform,
            )
        };
        if read == GDI_ERROR as u32 {
            return Err(format!("Cannot rasterize Segoe UI glyph {ch:?}").into());
        }
        let width = metrics.gmBlackBoxX as usize;
        let stride = width.next_multiple_of(4);
        if stride == 0 {
            return Ok(glyph);
        }
        let mut previous: Vec<usize> = vec![];
        let mut current = vec![];
        // Windows supplies top-down, DWORD-aligned rows with coverage from 0 to 64.
        // Merge equal spans on adjacent rows; all six APIs already blend vertex alpha.
        for (y, row) in bitmap
            .chunks_exact(stride)
            .take(metrics.gmBlackBoxY as usize)
            .enumerate()
        {
            let mut x = 0;
            while x < width {
                let start = x;
                let coverage = row[x];
                x += 1;
                while x < width && row[x] == coverage {
                    x += 1;
                }
                if coverage == 0 {
                    continue;
                }
                let left = metrics.gmptGlyphOrigin.x + start as i32;
                let length = (x - start) as i32;
                let existing = previous.iter().copied().find(|&i| {
                    let s = &glyph.spans[i];
                    s.x == left && s.width == length && s.coverage == coverage
                });
                let index = if let Some(i) = existing {
                    glyph.spans[i].height += 1;
                    i
                } else {
                    glyph.spans.push(Span {
                        x: left,
                        y: y as i32 - metrics.gmptGlyphOrigin.y,
                        width: length,
                        height: 1,
                        coverage,
                    });
                    glyph.spans.len() - 1
                };
                current.push(index);
            }
            std::mem::swap(&mut previous, &mut current);
            current.clear();
        }
        Ok(glyph)
    }
}

pub(crate) struct UiFont {
    pub scale: f32,
    baseline_from_center: i32,
    glyphs: Vec<Glyph>,
}

impl UiFont {
    pub fn new(scale: f32) -> Result<Self> {
        let face = FontDc::new((EM_DIP * scale).round().max(1.0) as i32)?;
        let mut metrics = TEXTMETRICW::default();
        unsafe {
            GetTextMetricsW(face.dc, &mut metrics).ok()?;
        }
        let chars = (' '..='~').chain(['\u{00d7}']);
        let glyphs = chars
            .map(|c| Glyph::read(face.dc, c))
            .collect::<Result<_>>()?;
        Ok(Self {
            scale,
            baseline_from_center: metrics.tmAscent - metrics.tmHeight / 2,
            glyphs,
        })
    }
    fn glyph(&self, c: char) -> &Glyph {
        let i = match c {
            ' '..='~' => c as usize - 32,
            '\u{00d7}' => 95,
            _ => b'?' as usize - 32,
        };
        &self.glyphs[i]
    }
    pub fn width(&self, text: &str) -> f32 {
        text.chars().map(|c| self.glyph(c).advance).sum::<i32>() as f32 / self.scale
    }
    pub fn draw(
        &self,
        out: &mut Vec<Vertex>,
        text: &str,
        x: f32,
        center_y: f32,
        color: [f32; 4],
        canvas: [f32; 2],
    ) {
        let mut pen = (x * self.scale).round() as i32;
        let baseline = (center_y * self.scale).round() as i32 + self.baseline_from_center;
        let sx = 2.0 / (canvas[0] * self.scale);
        let sy = 2.0 / (canvas[1] * self.scale);
        for c in text.chars() {
            let glyph = self.glyph(c);
            for s in &glyph.spans {
                let left = (pen + s.x) as f32 * sx - 1.;
                let right = (pen + s.x + s.width) as f32 * sx - 1.;
                let top = 1. - (baseline + s.y) as f32 * sy;
                let bottom = 1. - (baseline + s.y + s.height) as f32 * sy;
                let mut ink = color;
                ink[3] *= f32::from(s.coverage) / 64.;
                out.extend(
                    [
                        [left, top],
                        [right, top],
                        [right, bottom],
                        [left, top],
                        [right, bottom],
                        [left, bottom],
                    ]
                    .map(|position| Vertex {
                        position,
                        color: ink,
                    }),
                );
            }
            pen += glyph.advance;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_text_is_proportional_antialiased_and_dpi_aware() {
        let base = UiFont::new(1.).unwrap();
        for scale in [1., 1.25, 1.5, 2.] {
            let font = UiFont::new(scale).unwrap();
            assert!(font.width("WWW") > font.width("iii") * 1.8);
            assert!((font.width("Reset") - base.width("Reset")).abs() < 3.);
            assert!(
                font.glyph('S')
                    .spans
                    .iter()
                    .any(|s| (1..64).contains(&s.coverage))
            );
            assert!(font.glyph(' ').spans.is_empty());
            let mut vertices = vec![];
            font.draw(&mut vertices, "60 FPS", 8., 14., [1.; 4], [320., 180.]);
            assert!(!vertices.is_empty());
            assert!(vertices.iter().all(|v| (0. ..=1.).contains(&v.color[3])));
        }
    }
}
