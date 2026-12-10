use crate::{
    Backend,
    i18n::{Language, text},
    language_windows, native,
};
use std::{
    cell::{Cell, RefCell},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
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

// 仅从图形启动器打开的渲染窗口使用模态错误对话框
pub(super) const GUI_RENDER_ENV: &str = "RENDERER_TEST_TOOL_GUI_RENDER";

// 控件编号与 assets/windows/launcher.rc 中的定义一致
const API: i32 = 101;
const REFRESH: i32 = 102;
const WIDTH: i32 = 103;
const HEIGHT: i32 = 104;
const SYNC: i32 = 105;
const TOP: i32 = 106;
const STATUS: i32 = 107;
const LANGUAGE_PICKER: i32 = 108;
const BACKEND_LABEL: i32 = 109;
const WIDTH_LABEL: i32 = 110;
const HEIGHT_LABEL: i32 = 111;
const LANGUAGE_LABEL: i32 = 112;
const GPU: i32 = 114;
const GPU_LABEL: i32 = 115;
const AA: i32 = 116;
const LAYOUT_FIELDS: u32 = WM_APP + 1;
const SCAN_READY: u32 = WM_APP + 2;

enum ScanItem {
    Adapters(Vec<native::Adapter>),
    Backend(Backend),
}
struct Scan {
    rx: mpsc::Receiver<ScanItem>,
    preferred: Option<Backend>,
    rescan: bool,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

// 最后一次通知前先释放发送端，让界面在探测线程正常结束或异常展开时都能发现通道已关闭
// 工作线程不持有窗口拥有的数据
struct ScanOutput {
    tx: Option<mpsc::Sender<ScanItem>>,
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

    fn publish(&self, item: ScanItem) -> bool {
        if self.tx.as_ref().is_some_and(|tx| tx.send(item).is_ok()) {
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
    static GPUS: RefCell<Vec<native::Adapter>> = const { RefCell::new(Vec::new()) };
    static WANTED: RefCell<Option<native::Adapter>> = const { RefCell::new(None) };
    static DARK: Cell<bool> = const { Cell::new(false) };
    static NOTICE: RefCell<Notice> = const { RefCell::new(Notice::Empty) };
}

enum Notice {
    Empty,
    Scanning,
    NoneAvailable,
    Available(isize),
    Opened,
    Choose,
    Range { id: i32, min: u32, max: u32 },
    LaunchError(std::io::Error),
}

impl Notice {
    fn label(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Scanning => text!(launcher.scanning).into(),
            Self::NoneAvailable => text!(launcher.none).into(),
            Self::Available(count) => text!(launcher.available, count = count),
            Self::Opened => text!(launcher.opened).into(),
            Self::Choose => text!(launcher.choose).into(),
            Self::Range {
                id: WIDTH,
                min,
                max,
            } => text!(launcher.width_range, min = min, max = max),
            Self::Range { min, max, .. } => text!(launcher.height_range, min = min, max = max),
            Self::LaunchError(error) => text!(launcher.launch_error, error = error),
        }
    }
}

fn update_status(hwnd: HWND) {
    let label = NOTICE.with_borrow(Notice::label);
    unsafe {
        let _ = SetDlgItemTextW(hwnd, STATUS, &HSTRING::from(label));
    }
}
fn status(hwnd: HWND, notice: Notice) {
    NOTICE.replace(notice);
    update_status(hwnd);
}

fn apply_language(hwnd: HWND) {
    let lang = Language::current();
    language_windows::set_launcher_language(hwnd, lang);
    let title = format!("{} - {}", text!(lang, launcher.title), crate::cli::VERSION);
    unsafe {
        let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
        for (id, caption) in [
            (GPU_LABEL, text!(lang, launcher.gpu)),
            (BACKEND_LABEL, text!(lang, launcher.backend)),
            (REFRESH, text!(lang, launcher.refresh)),
            (WIDTH_LABEL, text!(lang, launcher.width)),
            (HEIGHT_LABEL, text!(lang, launcher.height)),
            (SYNC, text!(lang, launcher.vsync)),
            (AA, text!(lang, launcher.aa)),
            (TOP, text!(lang, launcher.topmost)),
            (LANGUAGE_LABEL, text!(lang, launcher.language)),
            (IDOK.0, text!(lang, launcher.launch)),
        ] {
            let _ = SetDlgItemTextW(hwnd, id, &HSTRING::from(caption));
        }
    }
    if let Some(row) = (0..combo_for(hwnd, LANGUAGE_PICKER, CB_GETCOUNT, 0, 0).max(0) as usize)
        .find(|&i| combo_for(hwnd, LANGUAGE_PICKER, CB_GETITEMDATA, i, 0) == lang.code() as isize)
    {
        combo_for(hwnd, LANGUAGE_PICKER, CB_SETCURSEL, row, 0);
    }
    // 重建显示文字，按后端标识恢复选择，不重新探测驱动
    let choice = selected(hwnd);
    let items: Vec<_> = (0..combo(hwnd, CB_GETCOUNT, 0, 0).max(0) as usize)
        .filter_map(|row| backend_at(hwnd, row))
        .collect();
    if !items.is_empty() {
        combo(hwnd, CB_RESETCONTENT, 0, 0);
        for (row, api) in items.into_iter().enumerate() {
            if let Some(index) = insert_backend(hwnd, row, api)
                && Some(api) == choice
            {
                combo(hwnd, CB_SETCURSEL, index, 0);
            }
        }
    }
    fill_gpu_picker(hwnd);
    update_status(hwnd);
}

fn fill_gpu_picker(hwnd: HWND) {
    let wanted = WANTED.with_borrow(Clone::clone);
    let (mut labels, mut row) = GPUS.with_borrow(|cards| {
        let mut labels = vec![text!(launcher.auto_gpu).to_owned()];
        labels.extend(
            cards
                .iter()
                .enumerate()
                .map(|(i, a)| format!("#{i}  {}", a.label())),
        );
        let row = wanted
            .as_ref()
            .and_then(|w| cards.iter().position(|a| a.id == w.id))
            .map(|i| i + 1);
        (labels, row)
    });
    if row.is_none()
        && let Some(w) = wanted
    {
        row = Some(labels.len());
        labels.push(text!(launcher.gpu_offline, name = w.label()));
    }
    combo_for(hwnd, GPU, CB_RESETCONTENT, 0, 0);
    for label in labels {
        let caption = HSTRING::from(label);
        combo_for(hwnd, GPU, CB_ADDSTRING, 0, caption.as_ptr() as isize);
    }
    combo_for(hwnd, GPU, CB_SETCURSEL, row.unwrap_or(0), 0);
}

fn choose_gpu(hwnd: HWND) {
    let row = combo_for(hwnd, GPU, CB_GETCURSEL, 0, 0);
    let wanted = match row {
        0 => None,
        i if i > 0 => match GPUS.with_borrow(|v| v.get(i as usize - 1).cloned()) {
            Some(card) => Some(card),
            None => return, // 仍然选中已断开的显卡
        },
        _ => return,
    };
    if WANTED.with_borrow(|old| old.as_ref().map(|a| a.id) == wanted.as_ref().map(|a| a.id)) {
        return;
    }
    WANTED.replace(wanted);
    // 旧驱动调用即便稍后才完成，也不能把结果写回新列表
    scan_now(hwnd);
}

fn insert_backend(hwnd: HWND, at: usize, api: Backend) -> Option<usize> {
    let caption = HSTRING::from(api.label());
    let row = usize::try_from(combo(hwnd, CB_INSERTSTRING, at, caption.as_ptr() as isize)).ok()?;
    let id = Backend::ALL.iter().position(|&b| b == api).unwrap();
    combo(hwnd, CB_SETITEMDATA, row, id as isize);
    Some(row)
}
fn enable(hwnd: HWND, id: i32, on: bool) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id) {
            let _ = EnableWindow(control, on);
        }
    }
}
fn combo(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    combo_for(hwnd, API, msg, w, l)
}
fn combo_for(hwnd: HWND, id: i32, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendDlgItemMessageW(hwnd, id, msg, WPARAM(w), LPARAM(l)).0 }
}

fn backend_at(hwnd: HWND, row: usize) -> Option<Backend> {
    let id = usize::try_from(combo(hwnd, CB_GETITEMDATA, row, 0)).ok()?;
    Backend::ALL.get(id).copied()
}

fn selected(hwnd: HWND) -> Option<Backend> {
    backend_at(hwnd, usize::try_from(combo(hwnd, CB_GETCURSEL, 0, 0)).ok()?)
}

fn receive_scan(hwnd: HWND, rx: mpsc::Receiver<ScanItem>) -> (Option<Backend>, Arc<AtomicBool>) {
    let preferred =
        selected(hwnd).or_else(|| SCAN.with_borrow(|s| s.as_ref().and_then(|s| s.preferred)));
    let cancelled = Arc::new(AtomicBool::new(false));
    combo(hwnd, CB_RESETCONTENT, 0, 0);
    for id in [API, REFRESH, IDOK.0] {
        enable(hwnd, id, false);
    }
    status(hwnd, Notice::Scanning);
    SCAN.replace(Some(Scan {
        rx,
        preferred,
        rescan: false,
        cancelled: cancelled.clone(),
    }));
    (preferred, cancelled)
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
    scan_now(hwnd);
}

fn scan_now(hwnd: HWND) {
    let (tx, rx) = mpsc::channel();
    let (preferred, cancelled) = receive_scan(hwnd, rx);
    let wanted = WANTED.with_borrow(Clone::clone);
    let output = ScanOutput {
        tx: Some(tx),
        target: hwnd.0 as isize,
    };
    if let Err(e) = std::thread::Builder::new().spawn(move || {
        let test = |api, card: Option<&native::Adapter>| match native::probe(api, card) {
            Ok(_) => output.publish(ScanItem::Backend(api)),
            Err(e) => {
                eprintln!(
                    "{}",
                    text!(cli.detect_error, backend = api.label(), error = e)
                );
                true
            }
        };
        // 先提供无需等待驱动的 CPU 后端；显卡枚举和驱动探测都在后台执行
        if wanted.is_none() && !test(Backend::Software, None) {
            return;
        }
        let current = match native::adapters() {
            Ok(cards) => {
                let current = wanted
                    .as_ref()
                    .and_then(|w| cards.iter().find(|a| a.id == w.id))
                    .cloned();
                if !output.publish(ScanItem::Adapters(cards)) {
                    return;
                }
                current
            }
            Err(e) => {
                eprintln!("{e}");
                None
            }
        };
        if wanted.is_some() && current.is_none() {
            return;
        }
        let mut jobs: Vec<_> = Backend::ALL
            .into_iter()
            .filter(|&api| api != Backend::Software)
            .collect();
        if let Some(i) = jobs.iter().position(|&b| Some(b) == preferred) {
            jobs[..=i].rotate_right(1);
        }
        let next = AtomicUsize::new(0);
        let work = || {
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            while let Some(&api) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                if cancelled.load(Ordering::Relaxed) || !test(api, current.as_ref()) {
                    break;
                }
            }
        };
        std::thread::scope(|scope| {
            // 逻辑处理器不超过两个时只用一个探测线程，为窗口保留处理时间
            if std::thread::available_parallelism().is_ok_and(|n| n.get() > 2) {
                let _ = std::thread::Builder::new().spawn_scoped(scope, &work);
            }
            work();
        });
    }) {
        eprintln!("{}", text!(launcher.scan_error, error = e));
    }
}

fn poll_scan(hwnd: HWND) {
    // 发送控件消息前先释放 RefCell 的借用，因为 Win32 可能再次进入对话框过程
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
    for item in new {
        let api = match item {
            ScanItem::Adapters(cards) => {
                GPUS.replace(cards);
                fill_gpu_picker(hwnd);
                continue;
            }
            ScanItem::Backend(api) => api,
        };
        let id = Backend::ALL.iter().position(|&b| b == api).unwrap() as isize;
        let count = combo(hwnd, CB_GETCOUNT, 0, 0).max(0) as usize;
        let at = (0..count)
            .find(|&i| combo(hwnd, CB_GETITEMDATA, i, 0) > id)
            .unwrap_or(count);
        added |= insert_backend(hwnd, at, api).is_some();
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
            status(hwnd, Notice::NoneAvailable);
        } else {
            let count = combo(hwnd, CB_GETCOUNT, 0, 0);
            status(hwnd, Notice::Available(count));
        }
    }
}

fn render_command(hwnd: HWND) -> Result<Command, Notice> {
    let api = selected(hwnd).ok_or(Notice::Choose)?;
    unsafe {
        let value = |id, min, max| -> Result<u32, Notice> {
            let mut valid = BOOL::default();
            let v = GetDlgItemInt(hwnd, id, Some(&mut valid), false);
            if !valid.as_bool() || !(min..=max).contains(&v) {
                return Err(Notice::Range { id, min, max });
            }
            Ok(v)
        };
        let mut command = Command::new(std::env::current_exe().map_err(Notice::LaunchError)?);
        let checked = |id| {
            if IsDlgButtonChecked(hwnd, id) != 0 {
                "1"
            } else {
                "0"
            }
        };
        if let Some(card) = WANTED.with_borrow(Clone::clone) {
            command.args(["--gpu", &card.token()]);
        }
        command
            .env(GUI_RENDER_ENV, "1")
            .env(
                language_windows::LAUNCHER_ENV,
                (hwnd.0 as usize).to_string(),
            )
            .args([
                "--lang",
                Language::current().tag(),
                "--render",
                api.argument(),
                "--width",
                &value(WIDTH, 400, 7680)?.to_string(),
                "--height",
                &value(HEIGHT, 300, 4320)?.to_string(),
                "--vsync",
                checked(SYNC),
                "--aa",
                checked(AA),
            ])
            // 图形子进程通过窗口报告错误，无需继承启动器可能已释放的控制台句柄
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000);
        Ok(command)
    }
}

fn launch(hwnd: HWND) -> Result<(), Notice> {
    render_command(hwnd)?.spawn().map_err(Notice::LaunchError)?;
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
        for id in [
            GPU,
            API,
            REFRESH,
            WIDTH,
            HEIGHT,
            SYNC,
            AA,
            TOP,
            LANGUAGE_PICKER,
            IDOK.0,
        ] {
            if let Ok(control) = GetDlgItem(Some(hwnd), id) {
                let class = if dark && matches!(id, API | GPU | LANGUAGE_PICKER) {
                    w!("DarkMode_CFD")
                } else {
                    name
                };
                let _ = SetWindowTheme(control, class, None);
                if matches!(id, API | GPU | LANGUAGE_PICKER) {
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
                        Ok(()) => status(hwnd, Notice::Opened),
                        Err(notice) => status(hwnd, notice),
                    }
                } else if id == GPU && (wp.0 >> 16) as u32 == CBN_SELCHANGE {
                    choose_gpu(hwnd);
                } else if id == LANGUAGE_PICKER && (wp.0 >> 16) as u32 == CBN_SELCHANGE {
                    let row = combo_for(hwnd, id, CB_GETCURSEL, 0, 0);
                    if row >= 0
                        && let Some(lang) =
                            Language::from_code(
                                combo_for(hwnd, id, CB_GETITEMDATA, row as usize, 0) as usize,
                            )
                        && lang != Language::current()
                    {
                        lang.activate();
                        apply_language(hwnd);
                        language_windows::notify_renderers(lang);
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
                // 先让对话框按当前显示器的 DPI 缩放字体和子控件
                let _ = PostMessageW(Some(hwnd), LAYOUT_FIELDS, WPARAM(0), LPARAM(0));
                0
            }
            LAYOUT_FIELDS => {
                fields::update_status_font(hwnd);
                fields::layout(hwnd);
                1
            }
            WM_DRAWITEM if matches!(wp.0 as i32, API | GPU | LANGUAGE_PICKER) => {
                fields::draw_combo(hwnd, &*(lp.0 as *const DRAWITEMSTRUCT));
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
                language_windows::forget_launcher(hwnd);
                0
            }
            WM_NCDESTROY => {
                fields::release_status_font(hwnd);
                0
            }
            _ => 0,
        }
    }
}

fn initialize_fields(hwnd: HWND) {
    WANTED.replace(None);
    GPUS.with_borrow_mut(Vec::clear);
    fields::attach_edits(hwnd);
    fields::update_status_font(hwnd);
    for lang in Language::all() {
        let name = HSTRING::from(lang.name());
        let row = combo_for(
            hwnd,
            LANGUAGE_PICKER,
            CB_ADDSTRING,
            0,
            name.as_ptr() as isize,
        );
        if row >= 0 {
            combo_for(
                hwnd,
                LANGUAGE_PICKER,
                CB_SETITEMDATA,
                row as usize,
                lang.code() as isize,
            );
        }
    }
    NOTICE.replace(Notice::Empty);
    apply_language(hwnd);
    unsafe {
        let _ = SetDlgItemInt(hwnd, WIDTH, 1024, false);
        let _ = SetDlgItemInt(hwnd, HEIGHT, 576, false);
        let _ = CheckDlgButton(hwnd, TOP, BST_CHECKED);
        let _ = CheckDlgButton(hwnd, AA, BST_CHECKED);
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

        // 从 USER32 的对话框类继承窗口过程和附加存储空间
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
            &HSTRING::from(text!(launcher.title)),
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
            tx.send(ScanItem::Backend(Backend::Software)).unwrap();
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::Software));
            tx.send(ScanItem::Backend(Backend::D3d9)).unwrap();
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::D3d9));
            assert!(enabled(IDOK.0));
            tx.send(ScanItem::Backend(Backend::Vulkan)).unwrap();
            drop(tx);
            poll_scan(hwnd);
            assert_eq!(combo(hwnd, CB_GETCOUNT, 0, 0), 3);
            combo(hwnd, CB_SETCURSEL, 1, 0);

            let tx = begin();
            tx.send(ScanItem::Backend(Backend::OpenGl)).unwrap();
            tx.send(ScanItem::Backend(Backend::Vulkan)).unwrap();
            drop(tx);
            poll_scan(hwnd);
            assert_eq!(selected(hwnd), Some(Backend::Vulkan));
            assert_eq!(combo(hwnd, CB_GETCOUNT, 0, 0), 2);

            let tx = begin();
            tx.send(ScanItem::Backend(Backend::Software)).unwrap();
            poll_scan(hwnd);
            assert!(enabled(IDOK.0) && !enabled(REFRESH));
            // 确认当前唯一的选项；稍后检测到硬件后端也不应改变用户的选择
            dialog(
                hwnd,
                WM_COMMAND,
                WPARAM(((CBN_SELENDOK as usize) << 16) | API as usize),
                LPARAM(0),
            );
            tx.send(ScanItem::Backend(Backend::Vulkan)).unwrap();
            tx.send(ScanItem::Backend(Backend::D3d12)).unwrap();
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
                text!(launcher.none)
            );
            DestroyWindow(hwnd).unwrap();
        }
    }
}
