use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList};

/// 旧版 Windows 在双击程序时可能会分配控制台 显示启动器前只释放独占的控制台，
/// 保留与现有终端共享的控制台连接
pub(super) fn detach_private_console() {
    unsafe {
        if GetConsoleProcessList(&mut [0]) == 1 {
            let _ = FreeConsole();
        }
    }
}
