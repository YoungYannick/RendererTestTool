// Built as a launcher unit test so the fixture can drive the private dialog procedure.
use super::*;

// The fixture owns this hidden dialog. Render its client area into memory,
// without sampling the desktop or requiring other windows to be unobstructed.
fn render_client(hwnd: HWND) -> image::RgbImage {
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect).unwrap();
        let mut outer = RECT::default();
        GetWindowRect(hwnd, &mut outer).unwrap();
        let mut origin = POINT::default();
        ClientToScreen(hwnd, &mut origin).ok().unwrap();
        let (width, height) = (outer.right - outer.left, outer.bottom - outer.top);
        let dc = CreateCompatibleDC(None);
        assert!(!dc.is_invalid());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, bitmap.into());
        SendMessageW(
            hwnd,
            WM_PRINT,
            Some(WPARAM(dc.0 as usize)),
            Some(LPARAM(
                (PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as isize,
            )),
        );
        let _ = GdiFlush();
        let bytes =
            std::slice::from_raw_parts(bits.cast::<u8>(), width as usize * height as usize * 4);
        let rgb = image::RgbImage::from_fn(rect.right as u32, rect.bottom as u32, |x, y| {
            let i = ((y as i32 + origin.y - outer.top) as usize * width as usize
                + (x as i32 + origin.x - outer.left) as usize)
                * 4;
            image::Rgb([bytes[i + 2], bytes[i + 1], bytes[i]])
        });
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        rgb
    }
}

unsafe extern "system" fn fixture(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        initialize_fields(hwnd);
        return 1;
    }
    unsafe { dialog(hwnd, msg, wp, lp) }
}

fn bounds(hwnd: HWND, id: i32) -> RECT {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(GetDlgItem(Some(hwnd), id).unwrap(), &mut r).unwrap();
        let mut origin = POINT::default();
        ClientToScreen(hwnd, &mut origin).ok().unwrap();
        OffsetRect(&mut r, -origin.x, -origin.y).ok().unwrap();
        r
    }
}

fn assert_centered_ink(image: &image::RgbImage, r: RECT, numeric: bool) {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    let pixel = |x, y| image.get_pixel(x as u32, y as u32).0;
    let bg = pixel(r.left + 3 * w / 4, r.top + h / 2);
    // Ignore borders, dropdown arrow and focus outlines; measure only the glyphs.
    let xs = if numeric {
        r.left + w / 4..r.right - w / 4
    } else {
        r.left + 5..r.right - h
    };
    let mut x_range = i32::MAX..i32::MIN;
    let mut y_range = i32::MAX..i32::MIN;
    let mut count = 0;
    for y in r.top + h / 6..r.bottom - h / 6 {
        for x in xs.clone() {
            if pixel(x, y)
                .iter()
                .zip(bg)
                .filter(|(a, b)| a.abs_diff(*b) > 55)
                .count()
                >= 2
            {
                x_range.start = x_range.start.min(x);
                x_range.end = x_range.end.max(x + 1);
                y_range.start = y_range.start.min(y);
                y_range.end = y_range.end.max(y + 1);
                count += 1;
            }
        }
    }
    assert!(count > 12, "no visible text inside {r:?}");
    let tolerance = (h / 8).max(3);
    assert!(
        (y_range.start + y_range.end - r.top - r.bottom).abs() <= tolerance,
        "ink {y_range:?} is not vertically centered in {r:?}"
    );
    if numeric {
        assert!(
            (x_range.start + x_range.end - r.left - r.right).abs() <= tolerance,
            "ink {x_range:?} is not horizontally centered in {r:?}"
        );
    }
}

fn offscreen_dialog() -> HWND {
    offscreen_dialog_with(Some(fixture))
}

fn offscreen_dialog_with(proc: DLGPROC) -> HWND {
    init_launcher().unwrap();
    unsafe {
        let hwnd = CreateDialogParamW(
            Some(GetModuleHandleW(None).unwrap().into()),
            PCWSTR(100 as _),
            None,
            proc,
            LPARAM(0),
        )
        .unwrap();
        // Some themed controls omit the current value in WM_PRINT while hidden.
        // Keep the fixture offscreen, out of the taskbar, and never activate it.
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongW(
            hwnd,
            GWL_EXSTYLE,
            ((style & !WS_EX_APPWINDOW.0) | WS_EX_NOACTIVATE.0) as i32,
        );
        SetWindowPos(
            hwnd,
            None,
            -24000,
            -24000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        hwnd
    }
}

#[test]
#[ignore = "measures real graphics drivers; run on an idle desktop with --nocapture"]
fn measure_launcher_discovery() {
    use std::time::Instant;
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

    thread_local! {
        static INIT: Cell<Option<(Instant, Instant)>> = const { Cell::new(None) };
    }
    unsafe extern "system" fn timed_dialog(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
        if msg == WM_INITDIALOG {
            let entered = Instant::now();
            let result = unsafe { dialog(hwnd, msg, wp, lp) };
            INIT.set(Some((entered, Instant::now())));
            return result;
        }
        unsafe { dialog(hwnd, msg, wp, lp) }
    }

    unsafe {
        let start = Instant::now();
        let hwnd = offscreen_dialog_with(Some(timed_dialog));
        UpdateWindow(hwnd).ok().unwrap();
        let paint = start.elapsed();
        let (entered, returned) = INIT.take().unwrap();
        println!(
            "before_init_ms={} dialog_init_us={}",
            (entered - start).as_millis(),
            (returned - entered).as_micros()
        );
        let enabled = |id| IsWindowEnabled(GetDlgItem(Some(hwnd), id).unwrap()).as_bool();
        let (mut first, mut hardware) = (None, None);
        let timeout = SetTimer(Some(hwnd), 92, 30_000, None);
        assert_ne!(timeout, 0);
        let mut msg = MSG::default();
        loop {
            let elapsed = start.elapsed();
            if enabled(IDOK.0)
                && let Some(api) = selected(hwnd)
            {
                first.get_or_insert((elapsed, api));
            }
            let count = combo(hwnd, CB_GETCOUNT, 0, 0) as usize;
            if (0..count).any(|row| {
                Backend::ALL[combo(hwnd, CB_GETITEMDATA, row, 0) as usize] != Backend::Software
            }) {
                hardware.get_or_insert(elapsed);
            }
            if enabled(REFRESH) {
                let (at, api) = first.expect("no usable backend");
                let gpu = hardware.map_or_else(|| "n/a".to_owned(), |d| d.as_millis().to_string());
                println!(
                    "paint_ms={} first_ms={} first={api:?} gpu_ms={gpu} all_ms={} count={count}",
                    paint.as_millis(),
                    at.as_millis(),
                    elapsed.as_millis()
                );
                break;
            }
            assert!(GetMessageW(&mut msg, None, 0, 0).0 > 0);
            assert!(
                !(msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wParam.0 == timeout),
                "discovery timed out: active={}, first={first:?}, count={count}, refresh={}",
                SCAN.with_borrow(Option::is_some),
                enabled(REFRESH)
            );
            let _ = DispatchMessageW(&msg);
        }
        DestroyWindow(hwnd).unwrap();
    }
}

#[test]
fn launcher_exposes_its_window_class() {
    let hwnd = offscreen_dialog();
    unsafe {
        let mut name = [0u16; 64];
        let len = GetClassNameW(hwnd, &mut name);
        let mut class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            ..Default::default()
        };
        GetClassInfoExW(
            Some(GetModuleHandleW(None).unwrap().into()),
            PCWSTR(name.as_ptr()),
            &mut class,
        )
        .unwrap();
        assert!(!class.hIcon.is_invalid() && !class.hIconSm.is_invalid());
        DestroyWindow(hwnd).unwrap();
        assert_eq!(
            String::from_utf16_lossy(&name[..len as usize]),
            "RendererTestTool.Launcher"
        );
    }
}

#[test]
fn title_bar_can_minimize_and_restore() {
    let hwnd = offscreen_dialog();
    unsafe {
        let is_topmost = || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        assert!(is_topmost());
        for (checked, expected) in [(BST_UNCHECKED, false), (BST_CHECKED, true)] {
            CheckDlgButton(hwnd, TOP, checked).unwrap();
            SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(TOP as usize)), None);
            assert_eq!(is_topmost(), expected);
        }
        let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
        assert!(style.contains(WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX));
        assert!(!style.contains(WS_MAXIMIZEBOX));
        let menu = GetSystemMenu(hwnd, false);
        for command in [SC_MINIMIZE, SC_CLOSE] {
            let state = GetMenuState(menu, command, MF_BYCOMMAND);
            assert_eq!(state & (MF_DISABLED.0 | MF_GRAYED.0), 0);
        }
        for (command, minimized) in [(SC_MINIMIZE, true), (SC_RESTORE, false)] {
            SendMessageW(hwnd, WM_SYSCOMMAND, Some(WPARAM(command as usize)), None);
            assert_eq!(IsIconic(hwnd).as_bool(), minimized);
        }
        DestroyWindow(hwnd).unwrap();
    }
}

#[test]
fn themed_dialog_has_centered_numeric_edits_without_spinners() {
    let hwnd = offscreen_dialog();
    unsafe {
        assert!(FindWindowExW(Some(hwnd), None, w!("msctls_updown32"), None).is_err());
        for (id, value) in [(WIDTH, 1024), (HEIGHT, 576)] {
            let edit = GetDlgItem(Some(hwnd), id).unwrap();
            let style = GetWindowLongW(edit, GWL_STYLE);
            assert_eq!(style & (ES_CENTER | ES_NUMBER), ES_CENTER | ES_NUMBER);
            assert_eq!(style & ES_MULTILINE, 0);
            assert_ne!(style as u32 & WS_TABSTOP.0, 0);
            assert_eq!(GetDlgItemInt(hwnd, id, None, false), value);
        }
        assert_eq!(
            GetNextDlgTabItem(hwnd, GetDlgItem(Some(hwnd), WIDTH).ok(), false).unwrap(),
            GetDlgItem(Some(hwnd), HEIGHT).unwrap()
        );
        let (tx, rx) = mpsc::channel();
        receive_scan(hwnd, rx);
        for api in Backend::ALL {
            tx.send(api).unwrap();
        }
        drop(tx);
        poll_scan(hwnd);
        assert_eq!(selected(hwnd), Some(Backend::D3d12));
        let mut text = [0u16; 32];
        let n = GetWindowTextW(GetDlgItem(Some(hwnd), API).unwrap(), &mut text);
        assert_eq!(String::from_utf16_lossy(&text[..n as usize]), "Direct3D 12");
        for (dark, name) in [(false, "launcher-light.png"), (true, "launcher-dark.png")] {
            apply_theme(hwnd, dark);
            let image = render_client(hwnd);
            let background = image.get_pixel(2, 2);
            assert!(image.pixels().filter(|p| *p != background).count() > 500);
            crate::preview::save(name, &image);
            let api = bounds(hwnd, API);
            let refresh = bounds(hwnd, REFRESH);
            assert!((api.top - refresh.top).abs() <= 1 && (api.bottom - refresh.bottom).abs() <= 1);
            let row = refresh.bottom - refresh.top;
            assert!(combo(hwnd, CB_GETITEMHEIGHT, 0, 0) >= (row * 2 / 3) as isize);
            for id in [WIDTH, HEIGHT] {
                let r = bounds(hwnd, id);
                assert!((r.bottom - r.top - row).abs() <= 1);
                assert_centered_ink(&image, r, true);
            }
            assert_centered_ink(&image, api, false);
            let footer_gap = image.height() as i32 - bounds(hwnd, IDOK.0).bottom;
            assert!((1..=row / 2).contains(&footer_gap));
        }
        DestroyWindow(hwnd).unwrap();
    }
}
