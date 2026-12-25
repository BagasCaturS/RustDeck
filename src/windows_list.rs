use std::{sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, broadcast};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenWindow {
    pub hwnd: u64,
    pub title: String,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsState {
    pub available: bool,
    pub windows: Vec<OpenWindow>,
}

#[derive(Clone)]
pub struct WindowsHandle {
    pub state: Arc<RwLock<WindowsState>>,
}

impl WindowsHandle {
    pub fn spawn(tx: broadcast::Sender<String>) -> Self {
        let state = Arc::new(RwLock::new(WindowsState::default()));
        let state_bg = state.clone();

        std::thread::Builder::new()
            .name("remotedeck-windows".into())
            .spawn(move || poll_loop(&state_bg, &tx))
            .ok();

        Self { state }
    }
}

fn broadcast_state(state: &Arc<RwLock<WindowsState>>, tx: &broadcast::Sender<String>) {
    let snapshot = state.blocking_read().clone();
    if let Ok(json) = serde_json::to_string(&serde_json::json!({
        "event": "windows_state",
        "state": snapshot,
    })) {
        let _ = tx.send(json);
    }
}

#[cfg(windows)]
fn poll_loop(state: &Arc<RwLock<WindowsState>>, tx: &broadcast::Sender<String>) {
    let mut last_sig = String::new();
    loop {
        let list = list_open_windows();
        let sig = list
            .iter()
            .map(|w| format!("{}:{}:{}", w.hwnd, if w.active { 1 } else { 0 }, w.title))
            .collect::<Vec<_>>()
            .join("|");

        if sig != last_sig {
            last_sig = sig;
            {
                let mut guard = state.blocking_write();
                guard.available = true;
                guard.windows = list;
            }
            broadcast_state(state, tx);
        }

        std::thread::sleep(Duration::from_millis(1200));
    }
}

#[cfg(not(windows))]
fn poll_loop(state: &Arc<RwLock<WindowsState>>, tx: &broadcast::Sender<String>) {
    {
        let mut guard = state.blocking_write();
        guard.available = false;
        guard.windows.clear();
    }
    broadcast_state(state, tx);
}

#[cfg(windows)]
pub fn list_open_windows() -> Vec<OpenWindow> {
    use windows::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowTextLengthW,
            GetWindowTextW, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
        },
    };
    use windows::core::BOOL;

    struct Collector {
        fg: usize,
        items: Vec<OpenWindow>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let is_tool = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
            let is_app = (ex_style & WS_EX_APPWINDOW.0) != 0;
            if is_tool && !is_app {
                return BOOL(1);
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return BOOL(1);
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let copied = GetWindowTextW(hwnd, &mut buf);
            if copied <= 0 {
                return BOOL(1);
            }
            let title = String::from_utf16_lossy(&buf[..copied as usize])
                .trim()
                .to_string();
            if title.is_empty() || is_ignored_title(&title) {
                return BOOL(1);
            }

            let collector = &mut *(lparam.0 as *mut Collector);
            let raw = hwnd.0 as usize;
            collector.items.push(OpenWindow {
                hwnd: raw as u64,
                title,
                active: raw == collector.fg,
            });
            BOOL(1)
        }
    }

    let fg = unsafe { GetForegroundWindow().0 as usize };
    let mut collector = Collector {
        fg,
        items: Vec::with_capacity(24),
    };
    let _ = unsafe {
        EnumWindows(
            Some(enum_cb),
            LPARAM(&mut collector as *mut Collector as isize),
        )
    };
    collector.items
}

#[cfg(windows)]
fn is_ignored_title(title: &str) -> bool {
    matches!(
        title,
        "Program Manager"
            | "Default IME"
            | "MSCTFIME UI"
            | "Windows Input Experience"
            | "Microsoft Text Input Application"
    )
}

#[cfg(windows)]
pub fn focus_window(hwnd_val: u64) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::{
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
                SendInput, VK_MENU,
            },
            WindowsAndMessaging::{
                BringWindowToTop, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW,
                GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow,
                SW_RESTORE, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow,
                SetWindowPos, ShowWindow, WS_EX_TOPMOST,
            },
        },
    };

    if hwnd_val == 0 {
        return Err("invalid window handle".into());
    }
    let hwnd = HWND(hwnd_val as usize as *mut core::ffi::c_void);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err("window is no longer open".into());
        }

        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }

        // Check if already intentionally topmost so we don't accidentally un-pin it.
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let already_topmost = (ex_style & WS_EX_TOPMOST.0) != 0;

        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let target_tid = GetWindowThreadProcessId(hwnd, None);

        let attached_fg =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let attached_target = target_tid != 0
            && target_tid != cur_tid
            && target_tid != fg_tid
            && AttachThreadInput(cur_tid, target_tid, true).as_bool();

        let _ = BringWindowToTop(hwnd);
        let mut focused = SetForegroundWindow(hwnd).as_bool();

        if !focused {
            // Brief Alt key press/release satisfies Windows foreground lock check.
            let alt_tap = [
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VK_MENU,
                            wScan: 0,
                            dwFlags: KEYBD_EVENT_FLAGS(0),
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VK_MENU,
                            wScan: 0,
                            dwFlags: KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                },
            ];
            let _ = SendInput(&alt_tap, size_of::<INPUT>() as i32);
            let _ = BringWindowToTop(hwnd);
            focused = SetForegroundWindow(hwnd).as_bool();
        }

        // Force Z-order above other windows without leaving it permanently pinned on top.
        if !already_topmost {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        } else {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }

        if attached_target {
            let _ = AttachThreadInput(cur_tid, target_tid, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }

        if !focused {
            let _ = SetForegroundWindow(hwnd);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn focus_window(_hwnd_val: u64) -> Result<(), String> {
    Err("only supported on Windows".into())
}

#[cfg(windows)]
pub fn get_window_icon_bmp(hwnd_val: u64) -> Option<Vec<u8>> {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, HGDIOBJ, SelectObject,
        },
        UI::WindowsAndMessaging::{
            DI_NORMAL, DrawIconEx, GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW, HICON, ICON_BIG,
            ICON_SMALL, ICON_SMALL2, IsWindow, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETICON,
        },
    };

    if hwnd_val == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_val as usize as *mut core::ffi::c_void);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return None;
        }

        let mut raw_icon: usize = 0;
        for kind in [ICON_BIG, ICON_SMALL, ICON_SMALL2] {
            let mut res: usize = 0;
            let ok = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                80,
                Some(&mut res),
            );
            if ok.0 != 0 && res != 0 {
                raw_icon = res;
                break;
            }
        }
        if raw_icon == 0 {
            let c1 = GetClassLongPtrW(hwnd, GCLP_HICON);
            if c1 != 0 {
                raw_icon = c1;
            } else {
                let c2 = GetClassLongPtrW(hwnd, GCLP_HICONSM);
                if c2 != 0 {
                    raw_icon = c2;
                }
            }
        }
        if raw_icon == 0 {
            return None;
        }

        let hicon = HICON(raw_icon as *mut core::ffi::c_void);
        let size: i32 = 32;
        let hdc = CreateCompatibleDC(None);
        if hdc.0.is_null() {
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        let hbm = match CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) if !b.0.is_null() && !bits.is_null() => b,
            _ => {
                let _ = DeleteDC(hdc);
                return None;
            }
        };

        let old = SelectObject(hdc, HGDIOBJ(hbm.0));
        let pixel_bytes = (size * size * 4) as usize;
        core::ptr::write_bytes(bits as *mut u8, 0, pixel_bytes);

        let drawn = DrawIconEx(hdc, 0, 0, hicon, size, size, 0, None, DI_NORMAL).is_ok();
        let pixels = if drawn {
            Some(core::slice::from_raw_parts(bits as *const u8, pixel_bytes).to_vec())
        } else {
            None
        };

        SelectObject(hdc, old);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        let _ = DeleteDC(hdc);

        let pixels = pixels?;
        if pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
            return None;
        }

        // Encode 32-bit BGRA BMP with BITMAPV4HEADER (108 bytes) for browser alpha transparency.
        const FILE_HDR: usize = 14;
        const DIB_HDR: usize = 108;
        let data_offset = (FILE_HDR + DIB_HDR) as u32;
        let file_size = data_offset + pixels.len() as u32;
        let mut out = Vec::with_capacity(file_size as usize);

        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&data_offset.to_le_bytes());

        out.extend_from_slice(&(DIB_HDR as u32).to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
        out.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
        out.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
        out.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
        out.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
        out.extend_from_slice(&0x7352_4742u32.to_le_bytes()); // LCS_sRGB
        out.extend_from_slice(&[0u8; 48]);

        out.extend_from_slice(&pixels);
        Some(out)
    }
}

#[cfg(not(windows))]
pub fn get_window_icon_bmp(_hwnd_val: u64) -> Option<Vec<u8>> {
    None
}
