use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList};

/// Older Windows versions can allocate a console on double-click. Release it
/// before showing the launcher, but keep an existing shell's console attached.
pub(super) fn detach_private_console() {
    unsafe {
        if GetConsoleProcessList(&mut [0]) == 1 {
            let _ = FreeConsole();
        }
    }
}
