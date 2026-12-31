//! A window that is never shown, to receive the messages Windows only sends to windows.

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub type OnMessage = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// Text as Windows takes it: UTF-16, ending with a zero.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Opens the window on a new thread, calls `ready` there, then handles messages until the process ends.
/// The thread sleeps between messages.
pub fn run(class: &'static str, on_message: OnMessage, ready: impl FnOnce(HWND) + Send + 'static) {
    let spawned = std::thread::Builder::new().name(class.into()).spawn(move || unsafe {
        let name = wide(class);
        let instance = GetModuleHandleW(std::ptr::null());
        let window_class = WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: instance, lpszClassName: name.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&window_class);
        // Not a message-only window: those miss broadcasts, such as the taskbar being made again.
        let hwnd = CreateWindowExW(0, name.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
        if hwnd.is_null() {
            eprintln!("ContainerUI: couldn't open {class}: {}", std::io::Error::last_os_error());
            return;
        }
        ready(hwnd);
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    });
    if let Err(e) = spawned {
        eprintln!("ContainerUI: couldn't start {class}: {e}");
    }
}
