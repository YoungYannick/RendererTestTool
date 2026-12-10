#![cfg(windows)]

use std::{
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{StationsAndDesktops::*, Threading::*},
        UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
    },
    core::{HSTRING, PWSTR},
};

const LAUNCHER: &str = "RendererTestTool.Launcher";
const RENDER: &str = "RendererTestRenderWindow";

// 在私有桌面运行真实进程，避免语言通知和测试点击影响用户打开的窗口
struct Desktop {
    name: Vec<u16>,
    original: HDESK,
    private: HDESK,
    processes: Vec<HANDLE>,
}

impl Desktop {
    fn new() -> Self {
        let name = format!("RendererTestTool-LanguageTest-{}", std::process::id());
        unsafe {
            let original = GetThreadDesktop(GetCurrentThreadId()).unwrap();
            let private = CreateDesktopW(
                &HSTRING::from(&name),
                None,
                None,
                DESKTOP_CONTROL_FLAGS(0),
                GENERIC_ALL.0,
                None,
            )
            .unwrap();
            SetThreadDesktop(private).unwrap();
            Self {
                name: name.encode_utf16().chain([0]).collect(),
                original,
                private,
                processes: vec![],
            }
        }
    }

    fn start(&mut self, args: &str) {
        let exe = env!("CARGO_BIN_EXE_RendererTestTool");
        let mut command: Vec<u16> = format!("\"{exe}\" {args}")
            .encode_utf16()
            .chain([0])
            .collect();
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(self.name.as_mut_ptr()),
            ..Default::default()
        };
        unsafe {
            let mut process = PROCESS_INFORMATION::default();
            CreateProcessW(
                &HSTRING::from(exe),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW,
                None,
                None,
                &startup,
                &mut process,
            )
            .unwrap();
            CloseHandle(process.hThread).unwrap();
            self.processes.push(process.hProcess);
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            for window in windows_of(RENDER).into_iter().chain(windows_of(LAUNCHER)) {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            for process in self.processes.drain(..) {
                WaitForSingleObject(process, 3000);
                let _ = CloseHandle(process);
            }
            let _ = SetThreadDesktop(self.original);
            let _ = CloseDesktop(self.private);
        }
    }
}

fn windows_of(class: &str) -> Vec<HWND> {
    let class = HSTRING::from(class);
    let mut found = Vec::new();
    while let Ok(hwnd) = unsafe { FindWindowExW(None, found.last().copied(), &class, None) } {
        found.push(hwnd);
    }
    found
}

fn wait<T>(what: &str, mut read: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(Instant::now() < until, "等待{what}超时");
        thread::sleep(Duration::from_millis(25));
    }
}

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> usize {
    let mut result = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            WPARAM(w),
            LPARAM(l),
            SMTO_ABORTIFHUNG,
            3000,
            Some(&mut result),
        )
    };
    assert_ne!(sent.0, 0, "窗口未响应消息 {msg}");
    result
}

fn caption(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = send(hwnd, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize);
    String::from_utf16_lossy(&buf[..n])
}

fn all_renderers(count: usize, title: &str) {
    wait(title, || {
        let windows = windows_of(RENDER);
        (windows.len() == count && windows.into_iter().all(|hwnd| caption(hwnd) == title))
            .then_some(())
    });
}

#[test]
#[ignore = "需要允许创建私有 Windows 桌面以测试跨进程窗口"]
fn launcher_and_running_renderers_change_language_in_place() {
    let mut desktop = Desktop::new();
    let version = env!("RENDERER_TOOL_VERSION");
    let english_title = format!("Renderer Test Tool - {version}");
    desktop.start("--lang=en");
    let launcher = wait("英文启动器", || {
        windows_of(LAUNCHER)
            .into_iter()
            .find(|&w| caption(w) == english_title)
    });
    let control = |id| unsafe { GetDlgItem(Some(launcher), id).unwrap() };
    let command = |id: i32, notification: u32| unsafe {
        PostMessageW(
            Some(launcher),
            WM_COMMAND,
            WPARAM(id as usize | ((notification as usize) << 16)),
            LPARAM(control(id).0 as isize),
        )
        .unwrap();
    };
    let choose = |language: &str| {
        let picker = control(108);
        let name = HSTRING::from(language);
        let row = send(picker, CB_SELECTSTRING, usize::MAX, name.as_ptr() as isize);
        assert_ne!(row as i32, -1, "语言菜单缺少 {language}");
        command(108, CBN_SELCHANGE);
    };
    let set_number = |id, value: &str| {
        send(
            control(id),
            WM_SETTEXT,
            0,
            HSTRING::from(value).as_ptr() as isize,
        );
    };
    desktop.start("--render software --width 400 --height 300 --lang zh-HK");
    all_renderers(1, "算繪測試：軟體算繪");
    wait("后端列表", || unsafe {
        IsWindowEnabled(control(102)).as_bool().then_some(())
    });
    let combo = control(101);
    let software = send(combo, CB_GETCOUNT, 0, 0) - 1;
    assert_eq!(send(combo, CB_SETCURSEL, software, 0), software);
    assert_eq!(caption(combo), "Software");
    set_number(103, "400");
    set_number(104, "300");
    command(IDOK.0, 0);
    wait("启动新渲染进程", || {
        let status = caption(control(107));
        assert!(!status.starts_with("Could not"), "{status}");
        (status == "Render window opened").then_some(())
    });
    wait("继承英文的渲染窗口", || {
        windows_of(RENDER)
            .into_iter()
            .find(|&w| caption(w) == "Render test: Software")
    });
    choose("简体中文");
    all_renderers(2, "渲染测试：软件渲染");
    assert_eq!(caption(launcher), format!("图形后端测试工具 - {version}"));
    assert_eq!(caption(control(107)), "已打开渲染窗口");
    assert_eq!(caption(control(108)), "简体中文");
    assert_eq!(caption(control(103)), "400");
    assert_eq!(send(combo, CB_GETCURSEL, 0, 0), software);
    choose("繁體中文");
    all_renderers(2, "算繪測試：軟體算繪");
    assert_eq!(caption(launcher), format!("圖形後端測試工具 - {version}"));
    assert_eq!(caption(control(107)), "已開啟算繪視窗");
    assert_eq!(caption(control(108)), "繁體中文");
    assert_eq!(caption(combo), "軟體算繪");
    assert_eq!(send(combo, CB_GETCURSEL, 0, 0), software);
    // 子进程的窗口可能还未建立，此时切换也不能漏掉它
    command(IDOK.0, 0);
    choose("English");
    all_renderers(3, "Render test: Software");
    assert_eq!(caption(launcher), english_title);
    assert_eq!(caption(control(108)), "English");
    set_number(103, "8");
    command(IDOK.0, 0);
    wait("英文尺寸提示", || {
        caption(control(107))
            .starts_with("Width must")
            .then_some(())
    });
    choose("简体中文");
    wait("中文尺寸提示", || {
        caption(control(107)).starts_with("宽度必须").then_some(())
    });
    assert_eq!(caption(control(103)), "8");
    desktop.start("--lang auto");
    let default_window = wait("自动识别语言的启动器", || {
        windows_of(LAUNCHER)
            .into_iter()
            .find(|&w| w != launcher && !caption(w).is_empty())
    });
    let default_title = caption(default_window);
    if caption(launcher) == default_title {
        choose("English");
    }
    desktop.start("");
    wait("重新启动时的系统语言", || {
        windows_of(LAUNCHER)
            .into_iter()
            .find(|&w| w != launcher && w != default_window && caption(w) == default_title)
    });
}
