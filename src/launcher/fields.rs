use super::*;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

fn dialog_units(hwnd: HWND, x: i32, y: i32) -> RECT {
    let mut r = RECT {
        right: x,
        bottom: y,
        ..Default::default()
    };
    unsafe {
        let _ = MapDialogRect(hwnd, &mut r);
    }
    r
}

pub(super) fn attach_edits(hwnd: HWND) {
    for id in [WIDTH, HEIGHT] {
        unsafe {
            if let Ok(edit) = GetDlgItem(Some(hwnd), id) {
                let _ = SetWindowSubclass(edit, Some(center_edit), 1, 0);
            }
        }
    }
}

const STATUS_FONT: PCWSTR = w!("RendererTestTool.StatusFont");

pub(super) fn update_status_font(hwnd: HWND) {
    unsafe {
        let Ok(status) = GetDlgItem(Some(hwnd), STATUS) else {
            return;
        };
        // 从普通标签取当前 DPI 的字体，把 9 磅缩至约 8 磅，保留字体、字重和字符集
        let base = SendDlgItemMessageW(hwnd, BACKEND_LABEL, WM_GETFONT, WPARAM(0), LPARAM(0));
        let mut face = LOGFONTW::default();
        if GetObjectW(
            HGDIOBJ(base.0 as _),
            size_of::<LOGFONTW>() as i32,
            Some((&raw mut face).cast()),
        ) == 0
        {
            return;
        }
        face.lfHeight = (face.lfHeight as f32 * 8. / 9.).round() as i32;
        let font = CreateFontIndirectW(&face);
        if font.is_invalid() {
            return;
        }
        let previous = GetPropW(hwnd, STATUS_FONT);
        if SetPropW(hwnd, STATUS_FONT, Some(HANDLE(font.0))).is_err() {
            let _ = DeleteObject(font.into());
            return;
        }
        SendMessageW(
            status,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        if !previous.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(previous.0));
        }
    }
}

pub(super) fn release_status_font(hwnd: HWND) {
    unsafe {
        if let Ok(font) = RemovePropW(hwnd, STATUS_FONT) {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }
    }
}

pub(super) fn layout(hwnd: HWND) {
    unsafe {
        for id in [WIDTH, HEIGHT] {
            if let Ok(edit) = GetDlgItem(Some(hwnd), id) {
                let _ = SetWindowPos(
                    edit,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
        let height = |id| {
            let mut r = RECT::default();
            GetWindowRect(GetDlgItem(Some(hwnd), id).ok()?, &mut r).ok()?;
            Some(r.bottom - r.top)
        };
        combo_for(
            hwnd,
            GPU,
            CB_SETDROPPEDWIDTH,
            dialog_units(hwnd, 300, 0).right as usize,
            0,
        );
        for (id, button) in [(GPU, REFRESH), (API, REFRESH), (LANGUAGE_PICKER, IDOK.0)] {
            let (Some(target), Some(current)) = (height(button), height(id)) else {
                continue;
            };
            // 资源中的高度控制下拉列表的展开范围；收起时的高度由选项高度决定
            let item = combo_for(hwnd, id, CB_GETITEMHEIGHT, usize::MAX, 0);
            if item > 0 {
                let inner = (item + (target - current) as isize).max(1);
                combo_for(hwnd, id, CB_SETITEMHEIGHT, 0, inner);
                combo_for(hwnd, id, CB_SETITEMHEIGHT, usize::MAX, inner);
            }
        }
    }
}

unsafe extern "system" fn center_edit(
    edit: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    border: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCALCSIZE => {
                // 该消息的两种参数布局都以拟设窗口的 RECT 开头
                let rect = lp.0 as *mut RECT;
                let top = (*rect).top;
                let result = DefSubclassProc(edit, msg, wp, lp);
                if let Ok(parent) = GetParent(edit) {
                    let line = dialog_units(parent, 0, 8).bottom;
                    let r = &mut *rect;
                    let _ = SetWindowSubclass(
                        edit,
                        Some(center_edit),
                        id,
                        (r.top - top).max(0) as usize,
                    );
                    r.top += ((r.bottom - r.top - line) / 2).max(0);
                }
                result
            }
            WM_NCPAINT | WM_PRINT => {
                let result = DefSubclassProc(edit, msg, wp, lp);
                if msg == WM_PRINT && lp.0 & PRF_NONCLIENT as isize == 0 {
                    return result;
                }
                let mut info = WINDOWINFO {
                    cbSize: size_of::<WINDOWINFO>() as u32,
                    ..Default::default()
                };
                if GetWindowInfo(edit, &mut info).is_ok()
                    && let Ok(parent) = GetParent(edit)
                {
                    let dc = if msg == WM_PRINT {
                        HDC(wp.0 as _)
                    } else {
                        GetWindowDC(Some(edit))
                    };
                    if !dc.is_invalid() {
                        // 用原生输入框的画刷只填充新增的内边距
                        let band = RECT {
                            left: info.rcClient.left - info.rcWindow.left,
                            top: border as i32,
                            right: info.rcClient.right - info.rcWindow.left,
                            bottom: info.rcClient.top - info.rcWindow.top,
                        };
                        let brush = SendMessageW(
                            parent,
                            WM_CTLCOLOREDIT,
                            Some(WPARAM(dc.0 as usize)),
                            Some(LPARAM(edit.0 as isize)),
                        );
                        FillRect(dc, &band, HBRUSH(brush.0 as _));
                        if msg == WM_NCPAINT {
                            ReleaseDC(Some(edit), dc);
                        }
                    }
                }
                result
            }
            WM_NCHITTEST => LRESULT(HTCLIENT as isize),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(edit, Some(center_edit), id);
                DefSubclassProc(edit, msg, wp, lp)
            }
            _ => DefSubclassProc(edit, msg, wp, lp),
        }
    }
}

pub(super) fn draw_combo(hwnd: HWND, item: &DRAWITEMSTRUCT) {
    unsafe {
        let dc = item.hDC;
        let saved = SaveDC(dc);
        let color = |system, dark| {
            COLORREF(if DARK.get() {
                dark
            } else {
                GetSysColor(system)
            })
        };
        let has = |flag: ODS_FLAGS| item.itemState.0 & flag.0 != 0;
        let (mut fg, bg) = if has(ODS_SELECTED) {
            (
                COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT)),
                COLORREF(GetSysColor(COLOR_HIGHLIGHT)),
            )
        } else {
            (
                color(COLOR_WINDOWTEXT, 0xeeeeee),
                color(COLOR_WINDOW, 0x303030),
            )
        };
        if has(ODS_DISABLED) {
            fg = color(COLOR_GRAYTEXT, 0xaaaaaa);
        }
        SetDCBrushColor(dc, bg);
        FillRect(dc, &item.rcItem, HBRUSH(GetStockObject(DC_BRUSH).0));
        let row = item.itemID as usize;
        let len = combo_for(hwnd, item.CtlID as i32, CB_GETLBTEXTLEN, row, 0);
        if len > 0 {
            let mut text = vec![0u16; len as usize + 1];
            let n = combo_for(
                hwnd,
                item.CtlID as i32,
                CB_GETLBTEXT,
                row,
                text.as_mut_ptr() as isize,
            );
            if n > 0 {
                let mut r = item.rcItem;
                r.left += dialog_units(hwnd, 2, 0).right;
                SetTextColor(dc, fg);
                SetBkMode(dc, TRANSPARENT);
                DrawTextW(
                    dc,
                    &mut text[..n as usize],
                    &mut r,
                    DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
        }
        if has(ODS_FOCUS) && !has(ODS_NOFOCUSRECT) {
            let _ = DrawFocusRect(dc, &item.rcItem);
        }
        let _ = RestoreDC(dc, saved);
    }
}
