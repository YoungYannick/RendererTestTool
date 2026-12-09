use super::*;
use crate::scene::{HudCache, Quat, SHAPES, Shape, make_vertices};

#[test]
fn clipped_quad_blends_shared_edges_once() {
    let mut frame = Frame::new(8, 8).unwrap();
    let corners = [[-2., 2.], [2., 2.], [2., -2.], [-2., -2.]];
    let quad = [0, 1, 2, 3, 2, 0].map(|i| Vertex {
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
        Vertex {
            position: [-1., 1.],
            color: [1., 0., 0., 1.],
        },
        Vertex {
            position: [1., 1.],
            color: [0., 1., 0., 1.],
        },
        Vertex {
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
        // GetPixel returns COLORREF (0x00BBGGRR), not a BGRA framebuffer word.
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
            false,
            "Speed 0.10",
            60.,
        )
        .unwrap()
    };
    let map2 = mesh(Shape::GlobeMap2);
    frame.rasterize(&map2);
    let previous = frame.pixels.clone();
    let map3 = mesh(Shape::GlobeMap3);
    assert!(map3.len() > map2.len() + 1000);
    frame.rasterize(&map3);
    let mut changed = 0;
    for y in 100..360 {
        for x in 210..480 {
            let index = y * w as usize + x;
            changed += usize::from(previous[index] != frame.pixels[index]);
        }
    }
    assert!(
        changed > 100,
        "no distinct map3 outlines in the globe region"
    );
    let image = image::RgbImage::from_fn(w, h, |x, y| {
        let [b, g, r, _] = frame.pixels[(y * w + x) as usize].to_le_bytes();
        image::Rgb([r, g, b])
    });
    crate::preview::save("software-map3.png", &image);
}
