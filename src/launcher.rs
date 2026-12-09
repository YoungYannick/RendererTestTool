use crate::{Backend, native};
use std::{
    cell::{Cell, RefCell},
    os::windows::process::CommandExt,
    process::Command,
    sync::{OnceLock, mpsc},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::*,
            Input::KeyboardAndMouse::EnableWindow,
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, Error, HSTRING, PCWSTR, w},
};

mod fields;

// Control IDs from assets/windows/launcher.rc.
const API: i32 = 101;
const REFRESH: i32 = 102;
const WIDTH: i32 = 103;
const HEIGHT: i32 = 104;
const SYNC: i32 = 105;
const TOP: i32 = 106;
const STATUS: i32 = 107;
const SCAN_TIMER: usize = 1;
const LAYOUT_FIELDS: u32 = WM_APP + 1;

struct Scan {
    rx: mpsc::Receiver<Backend>,
    preferred: Option<Backend>,
    rescan: bool,
}
thread_local! {
    static SCAN: RefCell<Option<Scan>> = const { RefCell::new(None) };
    static DARK: Cell<bool> = const { Cell::new(false) };
}

fn status(hwnd: HWND, text: &str) {
    unsafe {
        let _ = SetDlgItemTextW(hwnd, STATUS, &HSTRING::from(text));
    }
}
fn enable(hwnd: HWND, id: i32, on: bool) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id) {
            let _ = EnableWindow(control, on);
        }
    }
}
fn combo(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendDlgItemMessageW(hwnd, API, msg, WPARAM(w), LPARAM(l)).0 }
}

fn selected(hwnd: HWND) -> Option<Backend> {
    let row = usize::try_from(combo(hwnd, CB_GETCURSEL, 0, 0)).ok()?;
    let id = usize::try_from(combo(hwnd, CB_GETITEMDATA, row, 0)).ok()?;
    Backend::ALL.get(id).copied()
}

fn receive_scan(hwnd: HWND, rx: mpsc::Receiver<Backend>) {
    let preferred = selected(hwnd);
    combo(hwnd, CB_RESETCONTENT, 0, 0);
    for id in [API, REFRESH, IDOK.0] {
        enable(hwnd, id, false);
    }
    status(hwnd, "Checking graphics backends...");
    SCAN.replace(Some(Scan {
        rx,
        preferred,
        rescan: false,
    }));
    unsafe {
        SetTimer(Some(hwnd), SCAN_TIMER, 60, None);
    }
}

fn start_scan(hwnd: HWND) {
    if SCAN.with_borrow_mut(|s| {
        s.as_mut().is_some_and(|s| {
            s.rescan = true;
            true
        })
    }) {
        return;
    }
    let (tx, rx) = mpsc::channel();
    receive_scan(hwnd, rx);
    std::thread::spawn(move || {
        for (api, result) in native::detect() {
            match result {
                Ok(()) => {
                    if tx.send(api).is_err() {
                        break;
                    }
                }
                Err(e) => eprintln!("{}: {e}", api.label()),
            }
        }
    });
}

fn poll_scan(hwnd: HWND) {
    // Release the RefCell borrow before messaging any control: Win32 can reenter the dialog.
    let Some((new, preferred, done, rescan)) = SCAN.with_borrow_mut(|s| {
        let scan = s.as_ref()?;
        let mut new = vec![];
        let done = loop {
            match scan.rx.try_recv() {
                Ok(api) => new.push(api),
                Err(mpsc::TryRecvError::Empty) => break false,
                Err(mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        let result = (new, scan.preferred, done, scan.rescan);
        if done {
            *s = None;
        }
        Some(result)
    }) else {
        return;
    };
    for api in new {
        let text = HSTRING::from(api.label());
        let row = combo(hwnd, CB_ADDSTRING, 0, text.as_ptr() as isize);
        if row < 0 {
            continue;
        }
        let id = Backend::ALL.iter().position(|&b| b == api).unwrap();
        combo(hwnd, CB_SETITEMDATA, row as usize, id as isize);
        if selected(hwnd).is_none() || preferred == Some(api) {
            combo(hwnd, CB_SETCURSEL, row as usize, 0);
        }
        enable(hwnd, API, true);
        enable(hwnd, IDOK.0, true);
    }
    if done {
        unsafe {
            let _ = KillTimer(Some(hwnd), SCAN_TIMER);
        }
        enable(hwnd, REFRESH, true);
        if rescan {
            start_scan(hwnd);
        } else if selected(hwnd).is_none() {
            status(hwnd, "No supported graphics backend found.");
        } else {
            let count = combo(hwnd, CB_GETCOUNT, 0, 0);
            status(
                hwnd,
                &format!(
                    "{count} {} available",
                    if count == 1 { "backend" } else { "backends" }
                ),
            );
        }
    }
}

fn launch(hwnd: HWND) -> native::Result<()> {
    let api = selected(hwnd).ok_or("No supported graphics backend selected")?;
    unsafe {
        let value = |id, min, max| -> native::Result<u32> {
            let mut valid = BOOL::default();
            let v = GetDlgItemInt(hwnd, id, Some(&mut valid), false);
            if !valid.as_bool() || !(min..=max).contains(&v) {
                return Err(format!(
                    "{} must be {min} to {max}.",
                    if id == WIDTH { "Width" } else { "Height" }
                )
                .into());
            }
            Ok(v)
        };
        Command::new(std::env::current_exe()?)
            .args([
                "--render",
                api.argument(),
                "--width",
                &value(WIDTH, 400, 7680)?.to_string(),
                "--height",
                &value(HEIGHT, 300, 4320)?.to_string(),
                "--vsync",
                if IsDlgButtonChecked(hwnd, SYNC) != 0 {
                    "1"
                } else {
                    "0"
                },
            ])
            .creation_flags(0x0800_0000)
            .spawn()?;
    }
    Ok(())
}

fn theme(hwnd: HWND) {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let normal_contrast = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&raw mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && !contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    };
    let dark = normal_contrast && matches!(dark_light::detect(), Ok(dark_light::Mode::Dark));
    apply_theme(hwnd, dark);
}

fn apply_theme(hwnd: HWND, dark: bool) {
    DARK.set(dark);
    let value = BOOL::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const value).cast(),
            size_of::<BOOL>() as u32,
        );
        let name = if dark {
            w!("DarkMode_Explorer")
        } else {
            PCWSTR::null()
        };
        for id in [API, REFRESH, WIDTH, HEIGHT, SYNC, TOP, IDOK.0] {
            if let Ok(control) = GetDlgItem(Some(hwnd), id) {
                let class = if dark && id == API {
                    w!("DarkMode_CFD")
                } else {
                    name
                };
                let _ = SetWindowTheme(control, class, None);
                if id == API {
                    let mut info = COMBOBOXINFO {
                        cbSize: size_of::<COMBOBOXINFO>() as u32,
                        ..Default::default()
                    };
                    if GetComboBoxInfo(control, &mut info).is_ok() && !info.hwndList.is_invalid() {
                        let _ = SetWindowTheme(info.hwndList, name, None);
                    }
                }
            }
        }
        fields::layout(hwnd);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

fn topmost(hwnd: HWND) {
    unsafe {
        let level = if IsDlgButtonChecked(hwnd, TOP) != 0 {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let _ = SetWindowPos(
            hwnd,
            Some(level),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                initialize_fields(hwnd);
                if let Ok(module) = GetModuleHandleW(None)
                    && let Ok(icon) = LoadIconW(Some(module.into()), PCWSTR(1 as _))
                {
                    for kind in [ICON_SMALL, ICON_BIG] {
                        SendMessageW(
                            hwnd,
                            WM_SETICON,
                            Some(WPARAM(kind as usize)),
                            Some(LPARAM(icon.0 as isize)),
                        );
                    }
                }
                theme(hwnd);
                topmost(hwnd);
                start_scan(hwnd);
                1
            }
            WM_COMMAND => {
                let id = (wp.0 & 0xffff) as i32;
                if id == IDOK.0 {
                    match launch(hwnd) {
                        Ok(()) => status(hwnd, "Render window launched."),
                        Err(e) => status(hwnd, &e.to_string()),
                    }
                } else if id == IDCANCEL.0 {
                    let _ = EndDialog(hwnd, 0);
                } else if id == REFRESH {
                    start_scan(hwnd);
                } else if id == TOP {
                    topmost(hwnd);
                } else if id == API && (wp.0 >> 16) as u32 == CBN_SELCHANGE {
                    SCAN.with_borrow_mut(|s| {
                        if let Some(scan) = s {
                            scan.preferred = None;
                        }
                    });
                } else {
                    return 0;
                }
                1
            }
            WM_TIMER if wp.0 == SCAN_TIMER => {
                poll_scan(hwnd);
                1
            }
            WM_DISPLAYCHANGE => {
                start_scan(hwnd);
                1
            }
            WM_SETTINGCHANGE => {
                theme(hwnd);
                0
            }
            WM_DPICHANGED => {
                // Let the PMv2 dialog manager scale its font and children first.
                let _ = PostMessageW(Some(hwnd), LAYOUT_FIELDS, WPARAM(0), LPARAM(0));
                0
            }
            LAYOUT_FIELDS => {
                fields::layout(hwnd);
                1
            }
            WM_DRAWITEM if wp.0 == API as usize => {
                fields::draw_api(hwnd, &*(lp.0 as *const DRAWITEMSTRUCT));
                1
            }
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
            | WM_CTLCOLORBTN
                if DARK.get() =>
            {
                let dc = HDC(wp.0 as _);
                let bg = COLORREF(if matches!(msg, WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX) {
                    0x303030
                } else {
                    0x202020
                });
                SetTextColor(dc, COLORREF(0xeeeeee));
                SetBkColor(dc, bg);
                SetDCBrushColor(dc, bg);
                GetStockObject(DC_BRUSH).0 as isize
            }
            WM_CLOSE => {
                let _ = EndDialog(hwnd, 0);
                1
            }
            WM_DESTROY => {
                SCAN.replace(None);
                0
            }
            _ => 0,
        }
    }
}

fn initialize_fields(hwnd: HWND) {
    fields::attach_edits(hwnd);
    unsafe {
        let _ = SetDlgItemInt(hwnd, WIDTH, 1024, false);
        let _ = SetDlgItemInt(hwnd, HEIGHT, 576, false);
        let _ = CheckDlgButton(hwnd, TOP, BST_CHECKED);
    }
}

fn init_launcher() -> windows::core::Result<()> {
    static INIT: OnceLock<windows::core::Result<()>> = OnceLock::new();
    INIT.get_or_init(|| unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        })
        .ok()?;

        // Inherit the dialog procedure and its extra window storage from USER32.
        let mut class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            ..Default::default()
        };
        GetClassInfoExW(None, w!("#32770"), &mut class)?;
        class.style &= !CS_GLOBALCLASS;
        class.hInstance = GetModuleHandleW(None)?.into();
        class.lpszClassName = w!("RendererTestTool.Launcher");
        if RegisterClassExW(&class) == 0 {
            return Err(Error::from_thread());
        }
        Ok(())
    })
    .clone()
}

pub fn run() -> native::Result<()> {
    init_launcher()?;
    unsafe {
        if DialogBoxParamW(
            Some(GetModuleHandleW(None)?.into()),
            PCWSTR(100 as _),
            None,
            Some(dialog),
            LPARAM(0),
        ) == -1
        {
            return Err(Error::from_thread().into());
        }
    }
    Ok(())
}
pub fn show_error(message: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("Renderer Test Tool"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
#[path = "../tests/launcher/visual_tests.rs"]
mod visual_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

    #[test]
    fn discovery_updates_the_real_combo_and_handles_an_empty_scan() {
        init_launcher().unwrap();
        unsafe {
            let hwnd = CreateDialogParamW(
                Some(GetModuleHandleW(None).unwrap().into()),
                PCWSTR(100 as _),
                None,
                None,
                LPARAM(0),
            )
            .unwrap();
            let enabled = |id| IsWindowEnabled(GetDlgItem(Some(hwnd), id).unwrap()).as_bool();
            let begin = || {
                let (tx, rx) = mpsc::channel();
                receive_scan(hwnd, rx);
                tx
            };
            let tx = begin();
            assert!(!enabled(IDOK.0));
            tx.send(Backend::D3d9).unwrap();
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::D3d9));
            assert!(enabled(IDOK.0));
            tx.send(Backend::Vulkan).unwrap();
            drop(tx);
            poll_scan(hwnd);
            assert_eq!(combo(hwnd, CB_GETCOUNT, 0, 0), 2);
            combo(hwnd, CB_SETCURSEL, 1, 0);

            let tx = begin();
            tx.send(Backend::OpenGl).unwrap();
            tx.send(Backend::Vulkan).unwrap();
            drop(tx);
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::Vulkan));
            assert_eq!(combo(hwnd, CB_GETCOUNT, 0, 0), 2);

            let tx = begin();
            tx.send(Backend::Software).unwrap();
            drop(tx);
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::Software));
            assert!(enabled(IDOK.0));

            drop(begin());
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), None);
            assert_eq!(combo(hwnd, CB_GETCOUNT, 0, 0), 0);
            assert!(!enabled(IDOK.0));
            assert!(enabled(REFRESH));
            let mut text = [0u16; 64];
            let len = GetDlgItemTextW(hwnd, STATUS, &mut text);
            assert_eq!(
                String::from_utf16_lossy(&text[..len as usize]),
                "No supported graphics backend found."
            );
            DestroyWindow(hwnd).unwrap();
        }
    }
}
