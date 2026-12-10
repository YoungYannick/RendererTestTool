use super::*;
use crate::scene::{
    HudCache, Quat, SHAPES, SettingsView, Shape, ShapeFrame, ShapeMenuLayout, make_vertices,
    panel_top,
};

fn save_frame(name: &str, frame: &Frame) {
    let w = frame.size.width;
    let image = image::RgbImage::from_fn(w, frame.size.height, |x, y| {
        let [b, g, r, _] = frame.pixels[(y * w + x) as usize].to_le_bytes();
        image::Rgb([r, g, b])
    });
    crate::preview::save(name, &image);
}

#[test]
fn model_lines_rotate_and_antialias_at_two_dpi_scales() -> Result<()> {
    let mut frame = Frame::new(96, 64)?;
    crate::native::geometry::tests::check_model_lines(|mesh| {
        frame.draw_mesh(mesh);
        Ok(frame.pixels.iter().map(|p| *p as u8).collect())
    })
}

#[test]
fn clipped_quad_blends_shared_edges_once() {
    let mut frame = Frame::new(8, 8).unwrap();
    let corners = [[-2., 2.], [2., 2.], [2., -2.], [-2., -2.]];
    let quad = [0, 1, 2, 3, 2, 0].map(|i| RasterVertex {
        position: corners[i],
        color: [1., 0., 0., 0.5],
        edge: [0., 1.],
    });
    frame.rasterize(&quad);
    assert!(frame.pixels.iter().all(|&p| p == 0xff89_0909));
    frame.rasterize(&[quad[0]; 3]);
    assert!(frame.pixels.iter().all(|&p| p == 0xff12_1212));
    assert!(Frame::new(0, 8).is_err());
}

#[test]
fn interpolated_colors_survive_the_gdi_blit() {
    let mut frame = Frame::new(4, 4).unwrap();
    frame.rasterize(&[
        RasterVertex {
            position: [-1., 1.],
            color: [1., 0., 0., 1.],
            edge: [0., 1.],
        },
        RasterVertex {
            position: [1., 1.],
            color: [0., 1., 0., 1.],
            edge: [0., 1.],
        },
        RasterVertex {
            position: [-1., -1.],
            color: [0., 0., 1., 1.],
            edge: [0., 1.],
        },
    ]);
    unsafe {
        let dc = CreateCompatibleDC(None);
        assert!(!dc.is_invalid());
        let bitmap = CreateBitmap(4, 4, 1, 32, None);
        assert!(!bitmap.is_invalid());
        let old = SelectObject(dc, bitmap.into());
        let drawn = frame.blit(dc);
        let colors = [(0, 0), (0, 2), (3, 3)].map(|(x, y)| GetPixel(dc, x, y).0);
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        drawn.unwrap();
        // GetPixel 返回的 COLORREF 按 0x00BBGGRR 排列，与帧缓冲区的 BGRA 格式不同
        assert_eq!(colors, [0x0020_20bf, 0x009f_2040, 0x0012_1212]);
    }
}

fn globe_mesh(
    hud: &mut HudCache,
    (w, h): (u32, u32),
    shape: impl Into<ShapeFrame>,
    zoom: f32,
    settings: SettingsView,
    fps: f32,
) -> Mesh<'_> {
    make_vertices(
        hud,
        crate::i18n::Language::parse("zh-CN").unwrap(),
        1.,
        w as f32,
        h as f32,
        Quat::from_axis_angle([0., 1., 0.], -1.7),
        0.,
        zoom,
        Some(false),
        true,
        true,
        true,
        0.1,
        shape,
        settings,
        None,
        fps,
    )
    .unwrap()
}

#[test]
fn detailed_globes_draw_distinct_outlines_in_the_cpu_frame() {
    let (w, h) = (720, 480);
    let mut frame = Frame::new(w, h).unwrap();
    let mut hud = HudCache::default();
    let mut previous: Option<(usize, Vec<u32>)> = None;
    for (shape, preview) in [
        (Shape::GlobeMap2, None),
        (Shape::GlobeMap3, Some("software-map3.png")),
        (Shape::GlobeMap4, Some("software-map4.png")),
    ] {
        let mesh = globe_mesh(&mut hud, (w, h), shape, 1., SettingsView::Expanded, 60.);
        frame.draw_mesh(&mesh);
        if let Some((count, pixels)) = &previous {
            assert!(mesh.vertices.len() > count + 1000);
            let changed = (100..360)
                .flat_map(|y| (210..480).map(move |x| y * w as usize + x))
                .filter(|&i| pixels[i] != frame.pixels[i])
                .count();
            assert!(changed > 100, "切换地图后，地球区域未呈现更精细的轮廓");
        }
        if let Some(name) = preview {
            save_frame(name, &frame);
        }
        previous = Some((mesh.vertices.len(), frame.pixels.clone()));
    }
}

#[test]
fn map4_resolves_nauru_coastline_at_max_zoom() {
    use crate::{renderer::MAX_GLOBE_ZOOM, scene::tests::nauru_mesh};
    let mut hud = HudCache::default();
    let mut frame = Frame::new(640, 360).unwrap();
    let mut bounds = |zoom| {
        let mesh = nauru_mesh(&mut hud, zoom).unwrap();
        frame.draw_mesh(&mesh);
        let (mut x0, mut y0, mut x1, mut y1) = (640, 360, 0, 0);
        // 只看岛中心周围约 0.05°，低倍率留出线宽余量，避免把邻岛算进来
        let radius = (6. + 0.15 * zoom).ceil().min(150.) as usize;
        for y in 180 - radius..=180 + radius {
            for x in 320 - radius..=320 + radius {
                // 海岸轮廓比经纬线亮，采样区域也避开了设置按钮和帧率文字
                if frame.pixels[y * 640 + x] & 0xff > 200 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        assert!(x1 >= x0 && y1 >= y0, "没有画出瑙鲁海岸线");
        (x1 - x0 + 1, y1 - y0 + 1)
    };
    let small = bounds(8.);
    let large = bounds(MAX_GLOBE_ZOOM);
    assert!(small.0 <= 5 && small.1 <= 5, "{small:?}");
    assert!(large.0 > 140 && large.1 > 170, "{large:?}");
    println!("640×360 窗口中的瑙鲁：8× 为 {small:?} 像素，{MAX_GLOBE_ZOOM}× 为 {large:?} 像素");
    save_frame("map4-nauru-1024x.png", &frame);
}

#[test]
fn shape_fade_dims_model_pixels_and_keeps_the_controls_visible() {
    let (w, h) = (400, 300);
    let mut frame = Frame::new(w, h).unwrap();
    let mut hud = HudCache::default();
    let mut draw = |visible, opacity| {
        let shape = ShapeFrame {
            selected: Shape::Triangle,
            visible,
            opacity,
        };
        let mesh = globe_mesh(&mut hud, (w, h), shape, 1., SettingsView::Hidden, 60.);
        frame.draw_mesh(&mesh);
        frame.pixels.clone()
    };
    let full = draw(Shape::Square, 1.);
    let half = draw(Shape::Square, 0.5);
    let hidden = draw(Shape::Triangle, 0.);
    let triangle = draw(Shape::Triangle, 1.);
    let bg = pack(CLEAR);
    let mut edges = 0;
    let mut changed = 0;
    for y in 60..245 {
        for x in 75..325 {
            let i = y * w as usize + x;
            assert_eq!(hidden[i], bg);
            if full[i] != bg {
                let expected = ((full[i] & 255) + (bg & 255)) / 2;
                assert!((half[i] & 255).abs_diff(expected) <= 1);
                edges += 1;
            }
            changed += usize::from(triangle[i] != full[i]);
        }
    }
    assert!(edges > 100 && changed > 100);
    for rows in [10..55, 255..285] {
        let range = rows.start * w as usize..rows.end * w as usize;
        assert!(full[range.clone()].iter().any(|p| *p != bg));
        assert_eq!(full[range.clone()], hidden[range]);
    }
}

#[test]
fn zoom_changes_globe_pixels_without_scaling_the_controls() {
    let (w, h) = (400, 300);
    let mut frame = Frame::new(w, h).unwrap();
    let mut hud = HudCache::default();
    let mut render = |zoom, fps| {
        let mesh = globe_mesh(
            &mut hud,
            (w, h),
            Shape::GlobeMap1,
            zoom,
            SettingsView::Hidden,
            fps,
        );
        frame.draw_mesh(&mesh);
        (mesh.vertices.as_ptr(), frame.pixels.clone())
    };
    let (a, half) = render(0.5, 60.);
    let (b, full) = render(1., 60.);
    let (c, fps_changed) = render(1., 8.);
    assert!(a == b && b == c, "缩放或更新帧率文字时重新分配了顶点");
    let region =
        |x0, x1, y0, y1| (y0..y1).flat_map(move |y| (x0..x1).map(move |x| y * w as usize + x));
    // 这块区域位于半倍率地球外，但能看到原始大小的地球
    let annulus = region(100, 145, 100, 200);
    assert!(annulus.clone().all(|i| half[i] & 0xff == 0x12));
    assert!(annulus.filter(|&i| full[i] & 0xff > 60).count() > 20);
    assert!(region(284, 384, 260, 282).all(|i| half[i] == full[i]));
    assert!(region(80, 325, 65, 245).all(|i| full[i] == fps_changed[i]));
    assert!(region(250, 384, 12, 36).any(|i| full[i] != fps_changed[i]));
}

#[test]
fn small_window_draws_each_shape_label_in_its_clickable_area() {
    use crate::i18n::Language;
    let zh = Language::parse("zh-CN").unwrap();
    let tw = Language::parse("zh-TW").unwrap();
    let en = Language::parse("en-US").unwrap();
    let (w, h) = (400, 300);
    let menu = ShapeMenuLayout::new(w as f32, h as f32);
    let mut frame = Frame::new(w, h).unwrap();
    let mut hud = HudCache::default();
    let mut first_menu = None;
    for (lang, settings, preview) in [
        (zh, SettingsView::Hidden, Some("settings-hidden.png")),
        (zh, SettingsView::ShapeMenu, Some("settings-shapes.png")),
        (en, SettingsView::ShapeMenu, Some("settings-shapes-en.png")),
        (
            tw,
            SettingsView::ShapeMenu,
            Some("settings-shapes-zh-TW.png"),
        ),
        (zh, SettingsView::ShapeMenu, None),
    ] {
        let vertices = make_vertices(
            &mut hud,
            lang,
            1.,
            w as f32,
            h as f32,
            Quat::from_axis_angle([0., 1., 0.], -1.7),
            0.,
            1.,
            Some(false),
            true,
            true,
            true,
            0.1,
            Shape::Icosahedron,
            settings,
            None,
            60.,
        )
        .unwrap();
        frame.draw_mesh(&vertices);
        if let Some(name) = preview {
            save_frame(name, &frame);
        }
        if settings == SettingsView::ShapeMenu {
            if let Some(original) = &first_menu {
                assert_eq!(
                    &frame.pixels == original,
                    lang == zh,
                    "切换语言后画面未正确更新"
                );
            } else {
                first_menu = Some(frame.pixels.clone());
            }
            let mut ink = [0; SHAPES.len()];
            for y in 0..panel_top(h as f32) as u32 {
                for x in 0..w {
                    // 选项文字比菜单背景、选中项底色和分隔线都亮
                    if frame.pixels[(y * w + x) as usize] & 0xff > 160
                        && let Some(shape) = menu.shape_at(x as f32 + 0.5, y as f32 + 0.5)
                    {
                        ink[SHAPES.iter().position(|s| *s == shape).unwrap()] += 1;
                    }
                }
            }
            for (index, pixels) in ink.into_iter().enumerate() {
                assert!(
                    pixels > 15,
                    "{} 第 {index} 个形状的文字只有 {pixels} 个亮像素",
                    lang.tag()
                );
            }
        }

        // 设置展开时，重置按钮和收起设置按钮的边框颜色相同
        let border = |x: usize| frame.pixels[271 * w as usize + x];
        assert_eq!(border(180) == border(284), settings != SettingsView::Hidden);
    }
}
