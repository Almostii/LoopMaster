#[cfg(windows)]
mod imp {
    use core::ffi::c_void;

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;

    /// Windows 11 原生 8px 圆角（最大化时 DWM 自动切回直角）。
    const DWMWCP_ROUND: u32 = 2;

    /// COLORREF 格式 `0x00BBGGRR`：柔和边框色，避免无边框阴影恢复后出现刺眼黑边。
    const BORDER_COLOR_LIGHT: u32 = 0x00E4_DAD2; // #d2dae4
    const BORDER_COLOR_DARK: u32 = 0x0054_463C; // #3c4654

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    fn set_attr(hwnd: *mut c_void, attr: u32, value: u32) {
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                attr,
                (&value as *const u32).cast::<c_void>(),
                core::mem::size_of::<u32>() as u32,
            );
        }
    }

    pub(crate) fn apply_window_chrome(window: &tauri::WebviewWindow, is_dark: bool) {
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        let ptr = hwnd.0;
        let dark: u32 = u32::from(is_dark);
        let border: u32 = if is_dark {
            BORDER_COLOR_DARK
        } else {
            BORDER_COLOR_LIGHT
        };
        set_attr(ptr, DWMWA_USE_IMMERSIVE_DARK_MODE, dark);
        set_attr(ptr, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_attr(ptr, DWMWA_BORDER_COLOR, border);
    }
}

#[cfg(not(windows))]
mod imp {
    pub(crate) fn apply_window_chrome(_window: &tauri::WebviewWindow, _is_dark: bool) {}
}

pub(crate) fn apply_window_chrome(window: &tauri::WebviewWindow, is_dark: bool) {
    imp::apply_window_chrome(window, is_dark);
}
