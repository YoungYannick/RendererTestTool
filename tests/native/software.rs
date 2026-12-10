use super::*;
use crate::scene::{
    HudCache, Quat, SHAPES, SettingsView, Shape, ShapeMenuLayout, make_vertices, panel_top,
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
fn clipped_quad_blends_shared_edges_once() {
    let mut frame = Frame::new(8, 8).unwrap();
    let corners = [[-2., 2.], [2., 2.], [2., -2.], [-2., -2.]];
    let quad = [0, 1, 2, 3, 2, 0].map(|i| RasterVertex {
        position: corners[i],
        color: [1., 0., 0., 0.5],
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
        },
        RasterVertex {
            position: [1., 1.],
            color: [0., 1., 0., 1.],
        },
        RasterVertex {
            position: [-1., -1.],
            color: [0., 0., 1., 1.],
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
        // GetPixel 返回的 COLORREF 按 0x00BBGGRR 排列，与帧缓冲区的 BGRA 格式不同。
        assert_eq!(colors, [0x0020_20bf, 0x009f_2040, 0x0012_1212]);
    }
}

#[test]
fn third_globe_draws_distinct_detail_in_the_cpu_frame() {
    assert!(SHAPES.contains(&Shape::GlobeMap3));
    let (w, h) = (720, 480);
    let mut frame = Frame::new(w, h).unwrap();
    let mesh = |shape| {
        make_vertices(
            &mut HudCache::default(),
            crate::i18n::Language::current(),
            1.,
            w as f32,
            h as f32,
            Quat::from_axis_angle([0., 1., 0.], -1.7),
            0.,
            Some(false),
            true,
            true,
            0.1,
            shape,
            SettingsView::Expanded,
            None,
            60.,
        )
        .unwrap()
    };
    let map2 = mesh(Shape::GlobeMap2);
    frame.draw_mesh(&map2);
    let previous = frame.pixels.clone();
    let map3 = mesh(Shape::GlobeMap3);
    assert!(map3.vertices.len() > map2.vertices.len() + 1000);
    frame.draw_mesh(&map3);
    let mut changed = 0;
    for y in 100..360 {
        for x in 210..480 {
            let index = y * w as usize + x;
            changed += usize::from(previous[index] != frame.pixels[index]);
        }
    }
    assert!(changed > 100, "地球区域未呈现第三张地图特有的轮廓");
    save_frame("software-map3.png", &frame);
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
            Some(false),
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
                    // 选项文字比菜单背景、选中项底色和分隔线都亮。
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

        // 设置展开时，重置按钮和收起设置按钮的边框颜色相同。
        let border = |x: usize| frame.pixels[271 * w as usize + x];
        assert_eq!(border(180) == border(284), settings != SettingsView::Hidden);
    }
}
