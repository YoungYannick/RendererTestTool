use crate::{
    i18n::{Language, text},
    native::{CLEAR, Mesh, Result as RenderResult, Vertex, View},
    ui_font::UiFont,
};
use std::{collections::HashMap, sync::OnceLock};

pub(super) const SPEED_MIN: f32 = 0.0;
pub(super) const SPEED_MAX: f32 = 100.0;
const PANEL_MARGIN: f32 = 16.0;
pub(super) const PANEL_W: f32 = 204.0;
const PANEL_ROW_H: f32 = 26.0;
const PANEL_H: f32 = 160.0;
const CONTROL_H: f32 = 22.0;
const CONTROL_GAP: f32 = 4.0;
const MENU_TEXT_INSET: f32 = 5.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SettingsView {
    #[default]
    Hidden,
    Expanded,
    ShapeMenu,
}

#[derive(Clone, Copy)]
pub(super) struct HudRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl HudRect {
    pub(super) fn contains(self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

fn panel_background(left: f32, top: f32) -> HudRect {
    HudRect {
        x: left - 5.,
        y: top - 5.,
        w: PANEL_W + 10.,
        h: PANEL_H + 10.,
    }
}

impl SettingsView {
    pub(super) fn covers(self, x: f32, y: f32, width: f32, height: f32) -> bool {
        let (left, top) = (panel_left(width), panel_top(height));
        if self == Self::Hidden {
            return panel_buttons(left, top)[1].contains(x, y);
        }
        panel_background(left, top).contains(x, y)
            || (self == Self::ShapeMenu
                && ShapeMenuLayout::new(width, height).bounds.contains(x, y))
    }
}

pub(super) fn panel_buttons(left: f32, top: f32) -> [HudRect; 2] {
    let w = (PANEL_W - CONTROL_GAP) * 0.5;
    let y = panel_row_y(top, 4) + 32.;
    [left, left + w + CONTROL_GAP].map(|x| HudRect {
        x,
        y,
        w,
        h: CONTROL_H,
    })
}

// 在形状框与转速之间均分四行，给最小窗口的形状菜单保留原有高度
pub(super) fn panel_toggles(left: f32, top: f32) -> [HudRect; 4] {
    let start = panel_row_y(top, 1);
    let h = (panel_row_y(top, 4) - start) / 4.;
    std::array::from_fn(|i| HudRect {
        x: left,
        y: start + i as f32 * h,
        w: PANEL_W,
        h,
    })
}

pub(super) struct ShapeMenuLayout {
    bounds: HudRect,
    columns: usize,
    rows: usize,
}

impl ShapeMenuLayout {
    pub(super) fn new(width: f32, height: f32) -> Self {
        const COLUMN_W: f32 = 122.;
        let bottom = panel_background(panel_left(width), panel_top(height)).y - CONTROL_GAP;
        let available_h = (bottom - CONTROL_GAP).max(1.);
        let available_w = (width - 2. * PANEL_MARGIN).max(1.);
        let max_rows = ((available_h / CONTROL_H) as usize).max(1);
        let max_columns = ((available_w / COLUMN_W) as usize).max(1);
        let columns = SHAPES.len().div_ceil(max_rows).min(max_columns);
        let rows = SHAPES.len().div_ceil(columns);
        let w = (columns as f32 * COLUMN_W).max(PANEL_W).min(available_w);
        let h = (rows as f32 * CONTROL_H).min(available_h);
        let bounds = HudRect {
            x: width - PANEL_MARGIN - w,
            y: (bottom - h).max(CONTROL_GAP),
            w,
            h,
        };
        Self {
            bounds,
            columns,
            rows,
        }
    }

    fn cell(&self, index: usize) -> HudRect {
        let w = self.bounds.w / self.columns as f32;
        let h = self.bounds.h / self.rows as f32;
        HudRect {
            x: self.bounds.x + (index / self.rows) as f32 * w,
            y: self.bounds.y + (index % self.rows) as f32 * h,
            w,
            h,
        }
    }

    pub(super) fn shape_at(&self, x: f32, y: f32) -> Option<Shape> {
        SHAPES
            .iter()
            .copied()
            .enumerate()
            .find(|(i, _)| self.cell(*i).contains(x, y))
            .map(|(_, shape)| shape)
    }
}

fn add_rect(
    vertices: &mut Vec<Vertex>,
    x: f32,
    y: f32,
    rect_width: f32,
    rect_height: f32,
    color: [f32; 4],
) {
    let points = [
        [x, y],
        [x + rect_width, y],
        [x + rect_width, y + rect_height],
        [x, y + rect_height],
    ];
    let order = [0_usize, 1, 2, 0, 2, 3];

    for index in order {
        vertices.push(Vertex::overlay(points[index], color));
    }
}

#[derive(PartialEq)]
struct HudState {
    lang: Language,
    width: f32,
    height: f32,
    vsync: Option<bool>,
    antialias: bool,
    spin: bool,
    reverse: bool,
    speed: f32,
    shape: Shape,
    settings: SettingsView,
    speed_input: Option<String>,
    fps: u32,
}

#[derive(Default)]
pub(super) struct HudCache {
    font: Option<UiFont>,
    last: Option<HudState>,
    model: Option<(Shape, usize)>,
    fade_quad: Option<usize>,
    vertices: Vec<Vertex>,
}

#[derive(Clone, Copy)]
pub(super) struct ShapeFrame {
    pub selected: Shape,
    pub visible: Shape,
    pub opacity: f32,
}

impl From<Shape> for ShapeFrame {
    fn from(shape: Shape) -> Self {
        Self {
            selected: shape,
            visible: shape,
            opacity: 1.,
        }
    }
}

pub(super) fn make_vertices<'a>(
    hud: &'a mut HudCache,
    lang: Language,
    scale: f32,
    width: f32,
    height: f32,
    rotation: Quat,
    flat_angle: f32,
    model_scale: f32,
    vsync: Option<bool>,
    antialias: bool,
    spin: bool,
    reverse: bool,
    speed: f32,
    shape: impl Into<ShapeFrame>,
    settings: SettingsView,
    speed_input: Option<&str>,
    fps: f32,
) -> RenderResult<Mesh<'a>> {
    let ShapeFrame {
        selected,
        visible,
        opacity,
    } = shape.into();
    if hud
        .font
        .as_ref()
        .is_none_or(|f| f.scale != scale || f.family != lang.font())
    {
        hud.font = Some(UiFont::new(scale, lang.font())?);
        hud.last = None;
    }
    let state = HudState {
        lang,
        width,
        height,
        vsync,
        antialias,
        spin,
        reverse,
        speed,
        shape: selected,
        settings,
        speed_input: speed_input.map(str::to_owned),
        fps: fps.round() as u32,
    };
    let cached = hud.model.filter(|(shape, _)| *shape == visible);
    let fading = opacity < 1.;
    if hud.last.as_ref() != Some(&state) || cached.is_none() || hud.fade_quad.is_some() != fading {
        let mut overlay = Vec::new();
        if fading {
            // 在模型和控件之间用背景色淡化画面，不必同时绘制或保存两张地图
            add_rect(&mut overlay, 0., 0., width, height, CLEAR);
        }
        paint_hud(&mut overlay, hud.font.as_mut().unwrap(), &state)?;
        let hud_capacity = overlay.len().next_power_of_two();
        // 模型放在连续缓冲区的开头；刷新帧率、语言和设置时只改写末尾的界面顶点
        if let Some((_, len)) = cached {
            hud.vertices.truncate(len);
        } else {
            hud.vertices = model_edges(visible, hud_capacity);
            hud.model = Some((visible, hud.vertices.len()));
        }
        hud.fade_quad = fading.then_some(hud.vertices.len());
        hud.vertices.reserve_exact(hud_capacity);
        hud.vertices.extend(overlay);
        hud.last = Some(state);
    }
    if let Some(i) = hud.fade_quad {
        for vertex in &mut hud.vertices[i..i + 6] {
            vertex.color[3] = 1. - opacity;
        }
    }
    let q = if visible.is_flat() {
        Quat::from_axis_angle([0., 0., 1.], flat_angle)
    } else {
        rotation
    };
    Ok(Mesh {
        vertices: hud.vertices.as_slice().into(),
        view: View::new(
            q.into(),
            width,
            height,
            model_scale,
            if antialias { scale.recip() } else { 0. },
        ),
    })
}

fn paint_hud(vertices: &mut Vec<Vertex>, font: &mut UiFont, state: &HudState) -> RenderResult<()> {
    let HudState {
        lang,
        width,
        height,
        vsync,
        antialias,
        spin,
        reverse,
        speed,
        shape,
        settings,
        ref speed_input,
        fps,
    } = *state;
    let ink = [0.90, 0.91, 0.92, 1.];
    let muted = [0.72, 0.74, 0.76, 1.];
    let stroke = [0.36, 0.38, 0.40, 1.];
    let fill = [0.105, 0.11, 0.12, 1.];
    for (i, text) in [
        text!(lang, render.fps, fps = fps),
        text!(
            lang,
            render.size,
            width = width.round() as u32,
            height = height.round() as u32
        ),
    ]
    .iter()
    .enumerate()
    {
        let x = width - PANEL_MARGIN - font.width(text)?;
        font.draw(vertices, text, x, 24. + i as f32 * 21., muted)?;
    }
    let left = panel_left(width);
    let top = panel_top(height);
    let [reset, toggle] = panel_buttons(left, top);
    let box_control = |out: &mut Vec<Vertex>, rect: HudRect| {
        add_rect(out, rect.x, rect.y, rect.w, rect.h, stroke);
        add_rect(
            out,
            rect.x + 1.,
            rect.y + 1.,
            rect.w - 2.,
            rect.h - 2.,
            fill,
        );
    };
    let button = |out: &mut Vec<Vertex>, font: &mut UiFont, rect: HudRect, label: &str| {
        box_control(out, rect);
        let x = rect.x + (rect.w - font.width(label)?) * 0.5;
        font.draw(out, label, x, rect.y + rect.h * 0.5, ink)
    };
    if settings == SettingsView::Hidden {
        return button(vertices, font, toggle, text!(lang, render.expand));
    }

    let bg = panel_background(left, top);
    add_rect(vertices, bg.x, bg.y, bg.w, bg.h, [0.07, 0.07, 0.07, 0.93]);

    let dropdown_y = panel_row_y(top, 0);
    box_control(
        vertices,
        HudRect {
            x: left,
            y: dropdown_y,
            w: PANEL_W,
            h: CONTROL_H,
        },
    );
    font.draw(
        vertices,
        shape.label(lang),
        left + 8.,
        dropdown_y + 11.,
        ink,
    )?;
    let arrow = left + PANEL_W - 13.;
    add_line(
        vertices,
        arrow - 4.,
        dropdown_y + 9.,
        arrow,
        dropdown_y + 13.,
        1.3,
        muted,
    );
    add_line(
        vertices,
        arrow,
        dropdown_y + 13.,
        arrow + 4.,
        dropdown_y + 9.,
        1.3,
        muted,
    );

    let vsync_label = match vsync {
        Some(true) => text!(lang, render.vsync_on),
        Some(false) => text!(lang, render.vsync_off),
        None => text!(lang, render.vsync_driver),
    };
    let aa_label = if antialias {
        text!(lang, render.aa_on)
    } else {
        text!(lang, render.aa_off)
    };
    let spin_label = if spin {
        text!(lang, render.spin_on)
    } else {
        text!(lang, render.spin_off)
    };
    let reverse_label = if reverse {
        text!(lang, render.reverse_on)
    } else {
        text!(lang, render.reverse_off)
    };
    let toggles = [
        (vsync_label, vsync == Some(true)),
        (aa_label, antialias),
        (spin_label, spin),
        (reverse_label, reverse),
    ];
    for (rect, (label, checked)) in panel_toggles(left, top).into_iter().zip(toggles) {
        push_panel_toggle(vertices, font, rect.x, rect.y, label, checked, ink, stroke)?;
    }

    let speed_row_y = panel_row_y(top, 4);
    let value = speed_input
        .as_deref()
        .map_or_else(|| format!("{speed:.2}").into(), std::borrow::Cow::Borrowed);
    font.draw(
        vertices,
        &text!(lang, render.speed, value = value),
        left + 24.,
        speed_row_y + 9.,
        ink,
    )?;
    let track_left = left + 24.0;
    let track_width = PANEL_W - 24.0;
    let ratio = ((speed - SPEED_MIN) / (SPEED_MAX - SPEED_MIN)).clamp(0.0, 1.0);
    let bar_y = speed_row_y + 22.0;
    add_rect(vertices, track_left, bar_y, track_width, 2.0, stroke);
    add_rect(vertices, track_left, bar_y, track_width * ratio, 2.0, ink);

    button(vertices, font, reset, text!(lang, render.reset))?;
    button(vertices, font, toggle, text!(lang, render.collapse))?;
    if settings == SettingsView::ShapeMenu {
        let menu = ShapeMenuLayout::new(width, height);
        box_control(vertices, menu.bounds);
        for (i, option) in SHAPES.iter().enumerate() {
            let cell = menu.cell(i);
            if i > 0 && i % menu.rows == 0 {
                add_rect(
                    vertices,
                    cell.x,
                    cell.y + 1.,
                    1.,
                    menu.bounds.h - 2.,
                    stroke,
                );
            }
            if *option == shape {
                add_rect(
                    vertices,
                    cell.x + 2.,
                    cell.y + 1.,
                    cell.w - 4.,
                    cell.h - 2.,
                    [0.21, 0.23, 0.25, 1.],
                );
            }
            font.draw(
                vertices,
                option.label(lang),
                cell.x + MENU_TEXT_INSET,
                cell.y + cell.h * 0.5,
                ink,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn sample_mesh() -> RenderResult<Mesh<'static>> {
    let mut hud = HudCache::default();
    let view = make_vertices(
        &mut hud,
        Language::current(),
        1.,
        640.,
        360.,
        Quat::from_axis_angle([0., 1., 0.], 0.5),
        0.,
        1.,
        Some(false),
        true,
        true,
        true,
        0.1,
        Shape::GlobeMap3,
        SettingsView::Expanded,
        None,
        60.,
    )?
    .view;
    Ok(Mesh {
        vertices: hud.vertices.into(),
        view,
    })
}

pub(super) fn panel_left(width: f32) -> f32 {
    width - PANEL_W - PANEL_MARGIN
}

pub(super) fn panel_top(height: f32) -> f32 {
    height - PANEL_H - PANEL_MARGIN
}

pub(super) fn panel_row_y(top: f32, index: usize) -> f32 {
    top + index as f32 * PANEL_ROW_H
}

fn push_panel_toggle(
    vertices: &mut Vec<Vertex>,
    font: &mut UiFont,
    left: f32,
    row_y: f32,
    label: &str,
    checked: bool,
    ink: [f32; 4],
    stroke: [f32; 4],
) -> RenderResult<()> {
    let cb = 16.0_f32;
    add_rect(vertices, left, row_y + 1., cb, cb, stroke);
    add_rect(
        vertices,
        left + 1.,
        row_y + 2.,
        cb - 2.,
        cb - 2.,
        [0.10, 0.11, 0.12, 1.],
    );
    if checked {
        add_line(
            vertices,
            left + 3.,
            row_y + 8.,
            left + 7.,
            row_y + 12.,
            1.6,
            ink,
        );
        add_line(
            vertices,
            left + 7.,
            row_y + 12.,
            left + 13.,
            row_y + 5.,
            1.6,
            ink,
        );
    }
    font.draw(vertices, label, left + cb + 8., row_y + 9., ink)
}

pub(super) fn speed_from_x(x: f32, track_left: f32, track_width: f32) -> f32 {
    let ratio = ((x - track_left) / track_width).clamp(0.0, 1.0);
    SPEED_MIN + ratio * (SPEED_MAX - SPEED_MIN)
}

#[derive(Clone, Copy)]
pub(super) struct Quat {
    w: f32,
    x: f32,
    y: f32,
    z: f32,
}

impl From<Quat> for [f32; 4] {
    fn from(q: Quat) -> Self {
        [q.x, q.y, q.z, q.w]
    }
}

impl Quat {
    pub(super) fn from_axis_angle(axis: [f32; 3], angle: f32) -> Self {
        let (s, c) = (angle * 0.5).sin_cos();
        Self {
            w: c,
            x: axis[0] * s,
            y: axis[1] * s,
            z: axis[2] * s,
        }
    }

    pub(super) fn multiply(self, rhs: Self) -> Self {
        Self {
            w: self.w * rhs.w - self.x * rhs.x - self.y * rhs.y - self.z * rhs.z,
            x: self.w * rhs.x + self.x * rhs.w + self.y * rhs.z - self.z * rhs.y,
            y: self.w * rhs.y - self.x * rhs.z + self.y * rhs.w + self.z * rhs.x,
            z: self.w * rhs.z + self.x * rhs.y - self.y * rhs.x + self.z * rhs.w,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Triangle,
    Square,
    Pentagon,
    Hexagon,
    Star,
    Tetrahedron,
    Cube,
    Octahedron,
    Dodecahedron,
    Icosahedron,
    Geodesic1,
    Geodesic2,
    GlobeMap1,
    GlobeMap2,
    GlobeMap3,
    GlobeMap4,
}

pub(super) const SHAPES: [Shape; 16] = [
    Shape::Triangle,
    Shape::Square,
    Shape::Pentagon,
    Shape::Hexagon,
    Shape::Star,
    Shape::Tetrahedron,
    Shape::Cube,
    Shape::Octahedron,
    Shape::Dodecahedron,
    Shape::Icosahedron,
    Shape::Geodesic1,
    Shape::Geodesic2,
    Shape::GlobeMap1,
    Shape::GlobeMap2,
    Shape::GlobeMap3,
    Shape::GlobeMap4,
];

impl Shape {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Shape::Triangle => text!(lang, shape.triangle),
            Shape::Square => text!(lang, shape.square),
            Shape::Pentagon => text!(lang, shape.pentagon),
            Shape::Hexagon => text!(lang, shape.hexagon),
            Shape::Star => text!(lang, shape.star),
            Shape::Tetrahedron => text!(lang, shape.tetrahedron),
            Shape::Cube => text!(lang, shape.cube),
            Shape::Octahedron => text!(lang, shape.octahedron),
            Shape::Dodecahedron => text!(lang, shape.dodecahedron),
            Shape::Icosahedron => text!(lang, shape.icosahedron),
            Shape::Geodesic1 => text!(lang, shape.geodesic1),
            Shape::Geodesic2 => text!(lang, shape.geodesic2),
            Shape::GlobeMap1 => text!(lang, shape.globe1),
            Shape::GlobeMap2 => text!(lang, shape.globe2),
            Shape::GlobeMap3 => text!(lang, shape.globe3),
            Shape::GlobeMap4 => text!(lang, shape.globe4),
        }
    }

    fn is_flat(self) -> bool {
        matches!(
            self,
            Shape::Triangle | Shape::Square | Shape::Pentagon | Shape::Hexagon | Shape::Star
        )
    }

    pub(super) fn is_globe(self) -> bool {
        globe_source(self).is_some()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn nauru_mesh(hud: &mut HudCache, zoom: f32) -> RenderResult<Mesh<'_>> {
        // 以瑙鲁岛中心（东经 166.932°，南纬 0.521°）对准窗口中心
        let rotation = Quat::from_axis_angle([1., 0., 0.], (-0.521_f32).to_radians()).multiply(
            Quat::from_axis_angle([0., 1., 0.], (-166.932_f32).to_radians()),
        );
        make_vertices(
            hud,
            Language::current(),
            1.,
            640.,
            360.,
            rotation,
            0.,
            zoom,
            Some(false),
            true,
            false,
            false,
            0.1,
            Shape::GlobeMap4,
            SettingsView::Hidden,
            None,
            60.,
        )
    }

    #[test]
    #[ignore = "需要实际显卡和 Windows 图形会话"]
    fn zoomed_map4_draws_on_available_hardware() -> RenderResult<()> {
        use crate::{Backend, cli::SmokeProfile, native, renderer::MAX_GLOBE_ZOOM};
        let mut hud = HudCache::default();
        let mesh = nauru_mesh(&mut hud, MAX_GLOBE_ZOOM)?;
        for (api, probe) in native::detect(None) {
            if api == Backend::Software || probe.is_err() {
                continue;
            }
            let report = native::smoke(api, None, SmokeProfile::Basic, &mesh)
                .map_err(|e| format!("{} 绘制地图 4 失败：{e}", api.label()))?;
            println!(
                "{} / {}：地图 4（{MAX_GLOBE_ZOOM}×）绘制通过",
                api.label(),
                report.gpu.as_deref().unwrap_or("自动选卡")
            );
        }
        Ok(())
    }

    #[test]
    fn every_shape_is_clickable_above_the_settings_panel() {
        for (w, h) in [(400., 300.), (460., 325.), (1024., 576.)] {
            let menu = ShapeMenuLayout::new(w, h);
            let panel = panel_background(panel_left(w), panel_top(h));
            for (i, shape) in SHAPES.iter().enumerate() {
                let cell = menu.cell(i);
                assert!(cell.x >= 0. && cell.x + cell.w <= w);
                assert!(cell.y >= 0. && cell.y + cell.h <= panel.y);
                for (dx, dy) in [(1., 1.), (cell.w - 1., cell.h - 1.)] {
                    assert!(menu.shape_at(cell.x + dx, cell.y + dy) == Some(*shape));
                }
            }
        }
    }

    #[test]
    fn shape_labels_fit_the_smallest_window_at_each_scale() -> RenderResult<()> {
        let menu = ShapeMenuLayout::new(400., 300.);
        for scale in [1., 1.25, 1.5, 2.] {
            for lang in Language::all() {
                let mut font = UiFont::new(scale, lang.font())?;
                for (i, shape) in SHAPES.iter().enumerate() {
                    let label = shape.label(lang);
                    let width = font.width(label)?;
                    assert!(
                        width <= menu.cell(i).w - 2. * MENU_TEXT_INSET,
                        "缩放比例为 {scale} 时，“{label}”（宽 {width}）超出菜单项的文字区域"
                    );
                }
            }
        }
        Ok(())
    }
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn sphere_midpoint(
    points: &mut Vec<[f32; 3]>,
    cache: &mut HashMap<u64, usize>,
    a: usize,
    b: usize,
) -> usize {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    let key = ((lo as u64) << 32) | (hi as u64);
    if let Some(&index) = cache.get(&key) {
        return index;
    }
    let pa = points[a];
    let pb = points[b];
    let mut m = [pa[0] + pb[0], pa[1] + pb[1], pa[2] + pb[2]];
    let len = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt().max(0.0001);
    m = [m[0] / len, m[1] / len, m[2] / len];
    let index = points.len();
    points.push(m);
    cache.insert(key, index);
    index
}

fn icosahedron_geometry(level: usize) -> (Vec<[f32; 3]>, Vec<(usize, usize)>) {
    const PHI: f32 = 1.618_034;
    let base = [
        [-1.0, PHI, 0.0],
        [1.0, PHI, 0.0],
        [-1.0, -PHI, 0.0],
        [1.0, -PHI, 0.0],
        [0.0, -1.0, PHI],
        [0.0, 1.0, PHI],
        [0.0, -1.0, -PHI],
        [0.0, 1.0, -PHI],
        [PHI, 0.0, -1.0],
        [PHI, 0.0, 1.0],
        [-PHI, 0.0, -1.0],
        [-PHI, 0.0, 1.0],
    ];
    let norm = (1.0 + PHI * PHI).sqrt();
    let mut points: Vec<[f32; 3]> = base
        .iter()
        .map(|v| [v[0] / norm, v[1] / norm, v[2] / norm])
        .collect();

    let mut min_edge = f32::MAX;
    for i in 0..12 {
        for j in (i + 1)..12 {
            let d = dist3(points[i], points[j]);
            if d < min_edge {
                min_edge = d;
            }
        }
    }
    let threshold = min_edge * 1.05;

    let mut faces: Vec<(usize, usize, usize)> = Vec::new();
    for i in 0..12 {
        for j in (i + 1)..12 {
            for k in (j + 1)..12 {
                if dist3(points[i], points[j]) <= threshold
                    && dist3(points[j], points[k]) <= threshold
                    && dist3(points[i], points[k]) <= threshold
                {
                    faces.push((i, j, k));
                }
            }
        }
    }

    for _ in 0..level {
        let mut cache: HashMap<u64, usize> = HashMap::new();
        let mut next_faces: Vec<(usize, usize, usize)> = Vec::new();
        for &(a, b, c) in &faces {
            let ab = sphere_midpoint(&mut points, &mut cache, a, b);
            let bc = sphere_midpoint(&mut points, &mut cache, b, c);
            let ca = sphere_midpoint(&mut points, &mut cache, c, a);
            next_faces.push((a, ab, ca));
            next_faces.push((b, bc, ab));
            next_faces.push((c, ca, bc));
            next_faces.push((ab, bc, ca));
        }
        faces = next_faces;
    }

    let mut edges: Vec<(usize, usize)> = Vec::new();
    for &(a, b, c) in &faces {
        for (x, y) in [(a, b), (b, c), (c, a)] {
            let (lo, hi) = if x < y { (x, y) } else { (y, x) };
            if !edges.iter().any(|&(ex, ey)| ex == lo && ey == hi) {
                edges.push((lo, hi));
            }
        }
    }
    (points, edges)
}

fn regular_polygon(sides: usize, radius: f32) -> (Vec<[f32; 3]>, Vec<(usize, usize)>) {
    let points = (0..sides)
        .map(|i| {
            let angle =
                -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / sides as f32;
            [angle.cos() * radius, angle.sin() * radius, 0.0]
        })
        .collect();
    let edges = (0..sides).map(|i| (i, (i + 1) % sides)).collect();
    (points, edges)
}

fn polyhedron_geometry(shape: Shape) -> (Vec<[f32; 3]>, Vec<(usize, usize)>) {
    match shape {
        Shape::Triangle => (
            vec![[0.0, 0.9, 0.0], [-0.78, -0.45, 0.0], [0.78, -0.45, 0.0]],
            vec![(0, 1), (1, 2), (2, 0)],
        ),
        Shape::Square => (
            vec![
                [-0.7, -0.7, 0.0],
                [0.7, -0.7, 0.0],
                [0.7, 0.7, 0.0],
                [-0.7, 0.7, 0.0],
            ],
            vec![(0, 1), (1, 2), (2, 3), (3, 0)],
        ),
        Shape::Pentagon => regular_polygon(5, 0.8),
        Shape::Hexagon => regular_polygon(6, 0.8),
        Shape::Star => {
            let points = (0..10)
                .map(|i| {
                    let radius = if i % 2 == 0 { 0.85 } else { 0.34 };
                    let angle =
                        -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    [angle.cos() * radius, angle.sin() * radius, 0.0]
                })
                .collect();
            let edges = (0..10).map(|i| (i, (i + 1) % 10)).collect();
            (points, edges)
        }
        Shape::Tetrahedron => {
            let norm = 3.0_f32.sqrt();
            let points = vec![
                [1.0 / norm, 1.0 / norm, 1.0 / norm],
                [1.0 / norm, -1.0 / norm, -1.0 / norm],
                [-1.0 / norm, 1.0 / norm, -1.0 / norm],
                [-1.0 / norm, -1.0 / norm, 1.0 / norm],
            ];
            let edges = vec![(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
            (points, edges)
        }
        Shape::Cube => {
            let mut points = Vec::new();
            for &x in &[-1.0_f32, 1.0] {
                for &y in &[-1.0_f32, 1.0] {
                    for &z in &[-1.0_f32, 1.0] {
                        points.push([x * 0.6, y * 0.6, z * 0.6]);
                    }
                }
            }
            let idx = |x: usize, y: usize, z: usize| x * 4 + y * 2 + z;
            let mut edges = Vec::new();
            for x in 0..2 {
                for y in 0..2 {
                    edges.push((idx(x, y, 0), idx(x, y, 1)));
                }
            }
            for x in 0..2 {
                for z in 0..2 {
                    edges.push((idx(x, 0, z), idx(x, 1, z)));
                }
            }
            for y in 0..2 {
                for z in 0..2 {
                    edges.push((idx(0, y, z), idx(1, y, z)));
                }
            }
            (points, edges)
        }
        Shape::Octahedron => {
            let points = vec![
                [1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0],
            ];
            let mut edges = Vec::new();
            for a in 0..6 {
                for b in (a + 1)..6 {
                    let opposite = points[a][0] == -points[b][0]
                        && points[a][1] == -points[b][1]
                        && points[a][2] == -points[b][2];
                    if !opposite {
                        edges.push((a, b));
                    }
                }
            }
            (points, edges)
        }
        Shape::Dodecahedron => {
            const PHI: f32 = 1.618_034;
            let inv = 1.0 / PHI;
            let mut points = Vec::new();
            for &x in &[-1.0_f32, 1.0] {
                for &y in &[-1.0_f32, 1.0] {
                    for &z in &[-1.0_f32, 1.0] {
                        points.push([x, y, z]);
                    }
                }
            }
            for &y in &[-1.0_f32, 1.0] {
                for &z in &[-1.0_f32, 1.0] {
                    points.push([0.0, y * inv, z * PHI]);
                }
            }
            for &x in &[-1.0_f32, 1.0] {
                for &z in &[-1.0_f32, 1.0] {
                    points.push([x * inv, z * PHI, 0.0]);
                }
            }
            for &x in &[-1.0_f32, 1.0] {
                for &y in &[-1.0_f32, 1.0] {
                    points.push([x * PHI, 0.0, y * inv]);
                }
            }
            let norm = 3.0_f32.sqrt();
            let points: Vec<[f32; 3]> = points
                .into_iter()
                .map(|p| [p[0] / norm, p[1] / norm, p[2] / norm])
                .collect();
            let mut min_edge = f32::MAX;
            for i in 0..points.len() {
                for j in (i + 1)..points.len() {
                    min_edge = min_edge.min(dist3(points[i], points[j]));
                }
            }
            let mut edges = Vec::new();
            for i in 0..points.len() {
                for j in (i + 1)..points.len() {
                    if dist3(points[i], points[j]) <= min_edge * 1.05 {
                        edges.push((i, j));
                    }
                }
            }
            (points, edges)
        }
        Shape::Icosahedron => icosahedron_geometry(0),
        Shape::Geodesic1 => icosahedron_geometry(1),
        Shape::Geodesic2 => icosahedron_geometry(2),
        _ => (Vec::new(), Vec::new()),
    }
}

fn model_edges(shape: Shape, hud_capacity: usize) -> Vec<Vertex> {
    let mut vertices = Vec::new();
    if let Some(lines) = globe_data(shape) {
        let sphere = |p: &[f32; 2]| {
            let (lon, lat) = (p[0].to_radians(), p[1].to_radians());
            [lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()]
        };
        let layers = [(globe_graticule().as_slice(), 0.35), (lines, 0.85)];
        let segments: usize = layers
            .iter()
            .flat_map(|(paths, _)| paths.iter())
            .map(|path| path.len().saturating_sub(1))
            .sum();
        vertices.reserve_exact(segments * 6 + hud_capacity);
        for (paths, brightness) in layers {
            for path in paths {
                let mut points = path.iter().map(sphere);
                if let Some(mut a) = points.next() {
                    for b in points {
                        vertices.extend(Vertex::edge(a, b, brightness));
                        a = b;
                    }
                }
            }
        }
    } else {
        let (points, edges) = polyhedron_geometry(shape);
        vertices.reserve_exact(edges.len() * 6 + hud_capacity);
        for (i, j) in edges {
            vertices.extend(Vertex::edge(points[i], points[j], -1.));
        }
    }
    vertices
}

type GlobeCache = OnceLock<Vec<Vec<[f32; 2]>>>;
static GLOBE_MAP1: GlobeCache = OnceLock::new();
static GLOBE_MAP2: GlobeCache = OnceLock::new();
static GLOBE_MAP3: GlobeCache = OnceLock::new();
static GLOBE_MAP4: GlobeCache = OnceLock::new();
static GLOBE_GRATICULE: GlobeCache = OnceLock::new();

fn globe_source(shape: Shape) -> Option<(&'static GlobeCache, &'static [u8])> {
    Some(match shape {
        Shape::GlobeMap1 => (&GLOBE_MAP1, include_bytes!("../assets/maps/map1.json")),
        Shape::GlobeMap2 => (&GLOBE_MAP2, include_bytes!("../assets/maps/map2.json")),
        Shape::GlobeMap3 => (&GLOBE_MAP3, include_bytes!("../assets/maps/map3.json")),
        Shape::GlobeMap4 => (&GLOBE_MAP4, include_bytes!("../assets/maps/map4.json")),
        _ => return None,
    })
}

fn globe_data(shape: Shape) -> Option<&'static [Vec<[f32; 2]>]> {
    let (cache, bytes) = globe_source(shape)?;
    Some(cache.get_or_init(|| parse_topology(bytes)))
}

fn globe_graticule() -> &'static Vec<Vec<[f32; 2]>> {
    GLOBE_GRATICULE.get_or_init(build_graticule)
}

fn build_graticule() -> Vec<Vec<[f32; 2]>> {
    let mut lines = Vec::new();
    for lat in [-60.0_f32, -30.0, 0.0, 30.0, 60.0] {
        let mut points = Vec::new();
        let mut lon = -180.0_f32;
        while lon <= 180.0 {
            points.push([lon, lat]);
            lon += 5.0;
        }
        lines.push(points);
    }
    let mut lon = -180.0_f32;
    while lon < 180.0 {
        let mut points = Vec::new();
        let mut lat = -80.0_f32;
        while lat <= 80.0 {
            points.push([lon, lat]);
            lat += 5.0;
        }
        lines.push(points);
        lon += 30.0;
    }
    lines
}

fn parse_topology(bytes: &[u8]) -> Vec<Vec<[f32; 2]>> {
    let root: serde_json::Value = serde_json::from_slice(bytes).expect(text!(error.map_data));
    let scale = &root["transform"]["scale"];
    let translate = &root["transform"]["translate"];
    let sx = scale[0].as_f64().unwrap_or(1.0);
    let sy = scale[1].as_f64().unwrap_or(1.0);
    let tx = translate[0].as_f64().unwrap_or(0.0);
    let ty = translate[1].as_f64().unwrap_or(0.0);

    let mut arcs: Vec<Vec<[f32; 2]>> = Vec::new();
    if let Some(arc_array) = root["arcs"].as_array() {
        for arc in arc_array {
            let mut x = 0.0_f64;
            let mut y = 0.0_f64;
            let mut points = Vec::new();
            if let Some(deltas) = arc.as_array() {
                for delta in deltas {
                    if let Some(parts) = delta.as_array() {
                        if parts.len() >= 2 {
                            x += parts[0].as_f64().unwrap_or(0.0);
                            y += parts[1].as_f64().unwrap_or(0.0);
                            points.push([(tx + sx * x) as f32, (ty + sy * y) as f32]);
                        }
                    }
                }
            }
            arcs.push(points);
        }
    }

    let mut lines = Vec::new();
    if let Some(geometry) = root["objects"].get("countries") {
        collect_geometry(geometry, &arcs, &mut lines);
    }
    lines
}

fn collect_geometry(
    node: &serde_json::Value,
    arcs: &[Vec<[f32; 2]>],
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    match node.get("type").and_then(|value| value.as_str()) {
        Some("GeometryCollection") => {
            if let Some(children) = node.get("geometries").and_then(|value| value.as_array()) {
                for child in children {
                    collect_geometry(child, arcs, out);
                }
            }
        }
        Some("Polygon") => {
            if let Some(rings) = node.get("arcs").and_then(|value| value.as_array()) {
                for ring in rings {
                    line_from_arcs(ring, arcs, out);
                }
            }
        }
        Some("MultiPolygon") => {
            if let Some(polygons) = node.get("arcs").and_then(|value| value.as_array()) {
                for polygon in polygons {
                    if let Some(rings) = polygon.as_array() {
                        for ring in rings {
                            line_from_arcs(ring, arcs, out);
                        }
                    }
                }
            }
        }
        Some("MultiLineString") => {
            if let Some(parts) = node.get("arcs").and_then(|value| value.as_array()) {
                for part in parts {
                    line_from_arcs(part, arcs, out);
                }
            }
        }
        Some("LineString") => {
            if let Some(sequence) = node.get("arcs") {
                line_from_arcs(sequence, arcs, out);
            }
        }
        _ => {}
    }
}

fn line_from_arcs(
    sequence: &serde_json::Value,
    arcs: &[Vec<[f32; 2]>],
    out: &mut Vec<Vec<[f32; 2]>>,
) {
    let mut points: Vec<[f32; 2]> = Vec::new();
    if let Some(items) = sequence.as_array() {
        for item in items {
            let index = item.as_i64().unwrap_or(0);
            let (arc_index, reversed) = if index < 0 {
                ((!index) as usize, true)
            } else {
                (index as usize, false)
            };
            if let Some(arc) = arcs.get(arc_index) {
                if reversed {
                    for point in arc.iter().rev() {
                        push_unique_point(&mut points, *point);
                    }
                } else {
                    for point in arc.iter() {
                        push_unique_point(&mut points, *point);
                    }
                }
            }
        }
    }
    if points.len() > 1 {
        out.push(points);
    }
}

fn push_unique_point(points: &mut Vec<[f32; 2]>, point: [f32; 2]) {
    if points.last() != Some(&point) {
        points.push(point);
    }
}

fn add_line(
    vertices: &mut Vec<Vertex>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    thickness: f32,
    color: [f32; 4],
) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let length = (dx * dx + dy * dy).sqrt().max(0.0001);
    let nx = -dy / length * (thickness * 0.5);
    let ny = dx / length * (thickness * 0.5);
    let corners = [
        [x1 + nx, y1 + ny],
        [x2 + nx, y2 + ny],
        [x2 - nx, y2 - ny],
        [x1 - nx, y1 - ny],
    ];
    let order = [0_usize, 1, 2, 0, 2, 3];
    for index in order {
        let [px, py] = corners[index];
        vertices.push(Vertex::overlay([px, py], color));
    }
}
