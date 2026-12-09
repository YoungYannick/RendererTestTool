use crate::i18n::Language;
use std::{cell::OnceCell, rc::Rc, sync::OnceLock};
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::{HSTRING, w},
};
use winit::{
    error::EventLoopError,
    event_loop::{EventLoop, EventLoopProxy},
    platform::windows::EventLoopBuilderExtWindows,
};

pub(super) const RENDER_CLASS: &str = "RendererTestRenderWindow";
pub(super) const LAUNCHER_ENV: &str = "RENDERER_TEST_TOOL_LAUNCHER_HWND";

fn message_id() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("RendererTestTool.LanguageChanged.v1")) })
}

pub(super) fn set_launcher_language(hwnd: HWND, lang: Language) {
    unsafe {
        let _ = SetPropW(
            hwnd,
            w!("RendererTestTool.Language"),
            Some(HANDLE(lang.code() as _)),
        );
    }
}

pub(super) fn forget_launcher(hwnd: HWND) {
    unsafe {
        let _ = RemovePropW(hwnd, w!("RendererTestTool.Language"));
    }
}

// 窗口创建后再读取启动器当前的语言，补上子进程启动期间可能错过的通知
pub(super) fn launcher_language() -> Option<Language> {
    let hwnd = std::env::var(LAUNCHER_ENV).ok()?.parse::<usize>().ok()?;
    let value = unsafe { GetPropW(HWND(hwnd as _), w!("RendererTestTool.Language")) };
    Language::from_code(value.0 as usize)
}

pub(super) fn notify_renderers(lang: Language) {
    let message = message_id();
    if message == 0 {
        return;
    }
    let class = HSTRING::from(RENDER_CLASS);
    let mut previous = None;
    unsafe {
        while let Ok(window) = FindWindowExW(None, previous, &class, None) {
            let _ = PostMessageW(Some(window), message, WPARAM(lang.code()), LPARAM(0));
            previous = Some(window);
        }
    }
}

pub(super) fn render_event_loop() -> Result<EventLoop<Language>, EventLoopError> {
    let message = message_id();
    let proxy = Rc::new(OnceCell::<EventLoopProxy<Language>>::new());
    let receiver = proxy.clone();
    let mut builder = EventLoop::<Language>::with_user_event();
    builder.with_msg_hook(move |raw| {
        // winit 提供仅在本次回调内有效的 Win32 MSG 指针
        let msg = unsafe { &*raw.cast::<MSG>() };
        if message == 0 || msg.message != message {
            return false;
        }
        if let (Some(proxy), Some(lang)) = (receiver.get(), Language::from_code(msg.wParam.0)) {
            let _ = proxy.send_event(lang);
        }
        true
    });
    let events = builder.build()?;
    let _ = proxy.set(events.create_proxy());
    Ok(events)
}
