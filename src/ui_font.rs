use crate::{
    i18n::text,
    native::{Result, Vertex},
};
use std::collections::{HashMap, hash_map::Entry};
use windows::{Win32::Graphics::Gdi::*, core::HSTRING};

const EM_DIP: f32 = 15.0;

struct FontDc {
    dc: HDC,
    font: HFONT,
    previous: HGDIOBJ,
}

impl FontDc {
    fn new(pixel_height: i32, family: &str) -> Result<Self> {
        unsafe {
            let mut this = Self {
                dc: CreateCompatibleDC(None),
                font: HFONT::default(),
                previous: HGDIOBJ::default(),
            };
            if this.dc.is_invalid() {
                return Err(text!(error.font_dc).into());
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
                &HSTRING::from(family),
            );
            if this.font.is_invalid() {
                return Err(text!(error.font_create).into());
            }
            this.previous = SelectObject(this.dc, this.font.into());
            if this.previous.is_invalid() {
                return Err(text!(error.font_select).into());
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

#[cfg_attr(test, derive(PartialEq))]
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
            return Err(text!(error.glyph_measure, ch = ch).into());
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
            return Err(text!(error.glyph_bitmap, ch = ch).into());
        }
        let width = metrics.gmBlackBoxX as usize;
        let stride = width.next_multiple_of(4);
        if stride == 0 {
            return Ok(glyph);
        }
        let mut previous: Vec<usize> = vec![];
        let mut current = vec![];
        // Windows 按从上到下的顺序返回位图，每行按四字节对齐，覆盖度为 0 到 64
        // 将相邻行中相同的色段合并；渲染后端会按顶点透明度混合颜色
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
    pub family: &'static str,
    baseline_from_center: i32,
    face: FontDc,
    glyphs: HashMap<char, Glyph>,
}

impl UiFont {
    pub fn new(scale: f32, family: &'static str) -> Result<Self> {
        let face = FontDc::new((EM_DIP * scale).round().max(1.0) as i32, family)?;
        let mut metrics = TEXTMETRICW::default();
        unsafe {
            GetTextMetricsW(face.dc, &mut metrics).ok()?;
        }
        Ok(Self {
            scale,
            family,
            baseline_from_center: metrics.tmAscent - metrics.tmHeight / 2,
            face,
            glyphs: HashMap::new(),
        })
    }
    fn glyph(&mut self, c: char) -> Result<&Glyph> {
        // 按界面实际用到的字符缓存字形；测量和绘制共用同一份位图和字宽
        Ok(match self.glyphs.entry(c) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Glyph::read(self.face.dc, c)?),
        })
    }
    pub fn width(&mut self, text: &str) -> Result<f32> {
        let mut width = 0;
        for c in text.chars() {
            width += self.glyph(c)?.advance;
        }
        Ok(width as f32 / self.scale)
    }
    pub fn draw(
        &mut self,
        out: &mut Vec<Vertex>,
        text: &str,
        x: f32,
        center_y: f32,
        color: [f32; 4],
        canvas: [f32; 2],
    ) -> Result<()> {
        let mut pen = (x * self.scale).round() as i32;
        let baseline = (center_y * self.scale).round() as i32 + self.baseline_from_center;
        let sx = 2.0 / (canvas[0] * self.scale);
        let sy = 2.0 / (canvas[1] * self.scale);
        for c in text.chars() {
            let glyph = self.glyph(c)?;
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_text_is_proportional_antialiased_and_dpi_aware() {
        let family = crate::i18n::Language::parse("zh").unwrap().font();
        let base = UiFont::new(1., family).unwrap().width("重置").unwrap();
        for scale in [1., 1.25, 1.5, 2.] {
            let mut font = UiFont::new(scale, family).unwrap();
            assert!(font.width("WWW").unwrap() > font.width("iii").unwrap() * 1.8);
            assert!((font.width("重置").unwrap() - base).abs() < 3.);
            assert!(font.glyphs[&'重'].spans != font.glyphs[&'置'].spans);
            assert!(
                font.glyph('帧')
                    .unwrap()
                    .spans
                    .iter()
                    .any(|s| (1..64).contains(&s.coverage))
            );
            assert!(font.glyph(' ').unwrap().spans.is_empty());
            let mut vertices = vec![];
            font.draw(&mut vertices, "帧率：60", 8., 14., [1.; 4], [320., 180.])
                .unwrap();
            assert!(!vertices.is_empty());
            assert!(vertices.iter().all(|v| (0. ..=1.).contains(&v.color[3])));
        }
    }
}
