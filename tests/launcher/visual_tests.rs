// 作为启动器的单元测试编译，以便直接调用私有的对话框回调
use super::*;

// 将测试对话框的客户区直接绘制到内存中，无需截取桌面，也不受其他窗口遮挡的影响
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

fn control_text_size(hwnd: HWND, id: i32, text: &str) -> SIZE {
    unsafe {
        let control = GetDlgItem(Some(hwnd), id).unwrap();
        let dc = GetDC(Some(control));
        let font = SendMessageW(control, WM_GETFONT, None, None);
        let old = SelectObject(dc, HGDIOBJ(font.0 as _));
        let mut size = SIZE::default();
        let measured =
            GetTextExtentPoint32W(dc, &text.encode_utf16().collect::<Vec<_>>(), &mut size);
        SelectObject(dc, old);
        ReleaseDC(Some(control), dc);
        measured.ok().unwrap();
        size
    }
}

fn assert_centered_ink(image: &image::RgbImage, r: RECT, numeric: bool) {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    let pixel = |x, y| image.get_pixel(x as u32, y as u32).0;
    let bg = pixel(r.left + 3 * w / 4, r.top + h / 2);
    // 测量字形时，排除边框、下拉箭头和焦点轮廓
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
    assert!(count > 12, "区域 {r:?} 内没有可见文字");
    let tolerance = (h / 8).max(3);
    assert!(
        (y_range.start + y_range.end - r.top - r.bottom).abs() <= tolerance,
        "文字范围 {y_range:?} 未在 {r:?} 内垂直居中"
    );
    if numeric {
        assert!(
            (x_range.start + x_range.end - r.left - r.right).abs() <= tolerance,
            "文字范围 {x_range:?} 未在 {r:?} 内水平居中"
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
        // 部分主题控件隐藏时不会响应 WM_PRINT 绘制当前值
        // 将窗口放在屏幕外，不激活它，也不在任务栏中显示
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
#[ignore = "测量本机显卡驱动耗时，请在桌面空闲时加上 --nocapture 运行"]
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
                let (at, api) = first.expect("未发现可用的图形后端");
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
                "后端检测超时：检测中={}，首个后端={first:?}，后端数={count}，可刷新={}",
                SCAN.with_borrow(Option::is_some),
                enabled(REFRESH)
            );
            let _ = DispatchMessageW(&msg);
        }
        DestroyWindow(hwnd).unwrap();
    }
}

#[test]
fn launcher_exposes_its_window_class_and_localized_captions() {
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
        let title = format!("{} - {}", text!(launcher.title), crate::cli::VERSION);
        for (window, expected) in [
            (hwnd, title.as_str()),
            (
                GetDlgItem(Some(hwnd), GPU).unwrap(),
                text!(launcher.auto_gpu),
            ),
            (
                GetDlgItem(Some(hwnd), REFRESH).unwrap(),
                text!(launcher.refresh),
            ),
            (
                GetDlgItem(Some(hwnd), IDOK.0).unwrap(),
                text!(launcher.launch),
            ),
            (
                GetDlgItem(Some(hwnd), LANGUAGE_PICKER).unwrap(),
                Language::current().name(),
            ),
        ] {
            let mut caption = [0u16; 64];
            let n = GetWindowTextW(window, &mut caption);
            assert_eq!(String::from_utf16_lossy(&caption[..n as usize]), expected);
        }
        DestroyWindow(hwnd).unwrap();
        assert_eq!(
            String::from_utf16_lossy(&name[..len as usize]),
            "RendererTestTool.Launcher"
        );
    }
}

#[test]
fn gpu_choice_survives_reordering_and_never_launches_a_stale_backend() {
    let hwnd = offscreen_dialog();
    let card = |id| native::Adapter {
        id,
        name: "Same model".into(),
        output: None,
    };
    let (a, b) = (card(0x123), card(0x456));
    let (old, rx) = mpsc::channel();
    receive_scan(hwnd, rx);
    old.send(ScanItem::Adapters(vec![a.clone(), b.clone()]))
        .unwrap();
    old.send(ScanItem::Backend(Backend::Software)).unwrap();
    poll_scan(hwnd);
    assert_eq!(combo_for(hwnd, GPU, CB_GETCOUNT, 0, 0), 3);
    combo_for(hwnd, GPU, CB_SETCURSEL, 2, 0);
    choose_gpu(hwnd);
    assert!(old.send(ScanItem::Backend(Backend::OpenGl)).is_err());
    assert!(matches!(render_command(hwnd), Err(Notice::Choose)));
    let (tx, rx) = mpsc::channel();
    receive_scan(hwnd, rx);
    tx.send(ScanItem::Adapters(vec![b.clone(), a.clone()]))
        .unwrap();
    tx.send(ScanItem::Backend(Backend::Vulkan)).unwrap();
    poll_scan(hwnd);
    apply_language(hwnd);
    assert_eq!(combo_for(hwnd, GPU, CB_GETCURSEL, 0, 0), 1);
    let command = render_command(hwnd).ok().unwrap();
    let args: Vec<_> = command.get_args().filter_map(|s| s.to_str()).collect();
    assert!(args.windows(2).any(|w| w == ["--gpu", &b.token()]));
    assert!(args.windows(2).any(|w| w == ["--render", "vulkan"]));
    assert!(args.windows(2).any(|w| w == ["--aa", "1"]));
    unsafe { CheckDlgButton(hwnd, AA, BST_UNCHECKED).unwrap() };
    apply_language(hwnd);
    let next = render_command(hwnd).ok().unwrap();
    let next_args: Vec<_> = next.get_args().filter_map(|s| s.to_str()).collect();
    assert!(next_args.windows(2).any(|w| w == ["--aa", "0"]));

    let (tx, rx) = mpsc::channel();
    receive_scan(hwnd, rx);
    tx.send(ScanItem::Adapters(vec![a])).unwrap();
    drop(tx);
    poll_scan(hwnd);
    assert_eq!(combo_for(hwnd, GPU, CB_GETCURSEL, 0, 0), 2);
    assert!(matches!(render_command(hwnd), Err(Notice::Choose)));
    unsafe {
        DestroyWindow(hwnd).unwrap();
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
            tx.send(ScanItem::Backend(api)).unwrap();
        }
        drop(tx);
        poll_scan(hwnd);
        assert_eq!(selected(hwnd), Some(Backend::D3d12));
        let mut text = [0u16; 32];
        let n = GetWindowTextW(GetDlgItem(Some(hwnd), API).unwrap(), &mut text);
        assert_eq!(String::from_utf16_lossy(&text[..n as usize]), "Direct3D 12");
        let status = bounds(hwnd, STATUS);
        assert!(
            control_text_size(hwnd, STATUS, "Ag").cy
                < control_text_size(hwnd, BACKEND_LABEL, "Ag").cy
        );
        for lang in Language::all() {
            for notice in [
                text!(lang, launcher.available, count = Backend::ALL.len()),
                text!(lang, launcher.width_range, min = 400, max = 7680),
                text!(lang, launcher.height_range, min = 300, max = 4320),
            ] {
                let size = control_text_size(hwnd, STATUS, &notice);
                assert!(
                    size.cx <= status.right - status.left && size.cy <= status.bottom - status.top,
                    "状态栏无法完整显示：{notice}"
                );
            }
        }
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
            let gpu = bounds(hwnd, GPU);
            assert!((gpu.bottom - gpu.top - row).abs() <= 1 && gpu.bottom < api.top);
            let picker = bounds(hwnd, LANGUAGE_PICKER);
            let launch = bounds(hwnd, IDOK.0);
            assert!(picker.right < launch.left && (picker.top - launch.top).abs() <= 1);
            assert_eq!(
                combo_for(hwnd, LANGUAGE_PICKER, CB_GETCOUNT, 0, 0) as usize,
                Language::all().len()
            );
            assert!(combo(hwnd, CB_GETITEMHEIGHT, 0, 0) >= (row * 2 / 3) as isize);
            for id in [WIDTH, HEIGHT] {
                let r = bounds(hwnd, id);
                assert!((r.bottom - r.top - row).abs() <= 1);
                assert_centered_ink(&image, r, true);
            }
            assert_centered_ink(&image, api, false);
            let divider = bounds(hwnd, 113);
            assert!(picker.bottom.max(launch.bottom) < divider.top && divider.bottom < status.top);
            assert_centered_ink(&image, status, false);
            let footer_gap = image.height() as i32 - status.bottom;
            assert!((1..=row / 2).contains(&footer_gap));
        }
        DestroyWindow(hwnd).unwrap();
    }
}
