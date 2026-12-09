use crate::{Backend, native};
use std::{
    cell::{Cell, RefCell},
    os::windows::process::CommandExt,
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
        },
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

// Only render windows started by the graphical launcher should use a modal error dialog.
pub(super) const GUI_RENDER_ENV: &str = "RENDERER_TEST_TOOL_GUI_RENDER";

// Control IDs from assets/windows/launcher.rc.
const API: i32 = 101;
const REFRESH: i32 = 102;
const WIDTH: i32 = 103;
const HEIGHT: i32 = 104;
const SYNC: i32 = 105;
const TOP: i32 = 106;
const STATUS: i32 = 107;
const LAYOUT_FIELDS: u32 = WM_APP + 1;
const SCAN_READY: u32 = WM_APP + 2;

struct Scan {
    rx: mpsc::Receiver<Backend>,
    preferred: Option<Backend>,
    rescan: bool,
}

// Take the sender before the final notification so the UI observes disconnection,
// including when a probe unwinds. No window-owned data is passed to a worker.
struct ScanOutput {
    tx: Option<mpsc::Sender<Backend>>,
    target: isize,
}

impl ScanOutput {
    fn wake(&self) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.target as _)),
                SCAN_READY,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn publish(&self, api: Backend) -> bool {
        if self.tx.as_ref().is_some_and(|tx| tx.send(api).is_ok()) {
            self.wake();
            true
        } else {
            false
        }
    }
}

impl Drop for ScanOutput {
    fn drop(&mut self) {
        self.tx.take();
        self.wake();
    }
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

fn backend_at(hwnd: HWND, row: usize) -> Option<Backend> {
    let id = usize::try_from(combo(hwnd, CB_GETITEMDATA, row, 0)).ok()?;
    Backend::ALL.get(id).copied()
}

fn selected(hwnd: HWND) -> Option<Backend> {
    backend_at(hwnd, usize::try_from(combo(hwnd, CB_GETCURSEL, 0, 0)).ok()?)
}

fn receive_scan(hwnd: HWND, rx: mpsc::Receiver<Backend>) -> Option<Backend> {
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
    preferred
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
    let preferred = receive_scan(hwnd, rx);
    let output = ScanOutput {
        tx: Some(tx),
        target: hwnd.0 as isize,
    };
    if let Err(e) = std::thread::Builder::new().spawn(move || {
        let mut jobs = Backend::ALL;
        // Software needs no GPU driver. On refresh, also start the previous choice early.
        let software = jobs.iter().position(|&b| b == Backend::Software).unwrap();
        jobs[..=software].rotate_right(1);
        if let Some(i) = jobs.iter().position(|&b| Some(b) == preferred) {
            jobs[..=i].rotate_right(1);
        }
        let next = AtomicUsize::new(0);
        let work = || {
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            while let Some(&api) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                match native::probe(api, None) {
                    Ok(()) if !output.publish(api) => break, // The dialog closed.
                    Ok(()) => (),
                    Err(e) => eprintln!("{}: {e}", api.label()),
                }
            }
        };
        std::thread::scope(|scope| {
            // Leave time for the window on machines with only one or two logical CPUs.
            if std::thread::available_parallelism().is_ok_and(|n| n.get() > 2) {
                let _ = std::thread::Builder::new().spawn_scoped(scope, &work);
            }
            work();
        });
    }) {
        eprintln!("Could not start backend discovery: {e}");
    }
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
    let mut added = false;
    for api in new {
        let id = Backend::ALL.iter().position(|&b| b == api).unwrap() as isize;
        let count = combo(hwnd, CB_GETCOUNT, 0, 0).max(0) as usize;
        let at = (0..count)
            .find(|&i| combo(hwnd, CB_GETITEMDATA, i, 0) > id)
            .unwrap_or(count);
        let text = HSTRING::from(api.label());
        let row = combo(hwnd, CB_INSERTSTRING, at, text.as_ptr() as isize);
        if row < 0 {
            continue;
        }
        combo(hwnd, CB_SETITEMDATA, row as usize, id);
        added = true;
    }
    if added {
        let count = combo(hwnd, CB_GETCOUNT, 0, 0) as usize;
        let row = preferred.and_then(|api| (0..count).find(|&i| backend_at(hwnd, i) == Some(api)));
        combo(hwnd, CB_SETCURSEL, row.unwrap_or(0), 0);
        enable(hwnd, API, true);
        enable(hwnd, IDOK.0, true);
    }
    if done {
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
            .env(GUI_RENDER_ENV, "1")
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
                theme(hwnd);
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
                } else if id == API && matches!((wp.0 >> 16) as u32, CBN_SELCHANGE | CBN_SELENDOK) {
                    let choice = selected(hwnd);
                    SCAN.with_borrow_mut(|s| {
                        if let Some(scan) = s {
                            scan.preferred = choice;
                        }
                    });
                } else {
                    return 0;
                }
                1
            }
            SCAN_READY => {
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
        if let Ok(icon) = LoadIconW(Some(class.hInstance), PCWSTR(1 as _)) {
            class.hIcon = icon;
            class.hIconSm = icon;
        }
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
            tx.send(Backend::Software).unwrap();
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::Software));
            tx.send(Backend::D3d9).unwrap();
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::D3d9));
            assert!(enabled(IDOK.0));
            tx.send(Backend::Vulkan).unwrap();
            drop(tx);
            poll_scan(hwnd);
            assert_eq!(combo(hwnd, CB_GETCOUNT, 0, 0), 3);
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
            poll_scan(hwnd);
            assert!(enabled(IDOK.0) && !enabled(REFRESH));
            // Confirm the only visible choice; later hardware must not steal it.
            dialog(
                hwnd,
                WM_COMMAND,
                WPARAM(((CBN_SELENDOK as usize) << 16) | API as usize),
                LPARAM(0),
            );
            tx.send(Backend::Vulkan).unwrap();
            tx.send(Backend::D3d12).unwrap();
            drop(tx);
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::Software));
            assert_eq!(
                [0, 1, 2].map(|i| backend_at(hwnd, i)),
                [
                    Some(Backend::D3d12),
                    Some(Backend::Vulkan),
                    Some(Backend::Software)
                ]
            );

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
