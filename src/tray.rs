#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Open,
    CopyUrl,
    Quit,
}

#[cfg(target_os = "windows")]
pub fn spawn_tray(proxy: tao::event_loop::EventLoopProxy<TrayEvent>) {
    use std::sync::OnceLock;
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
            UI::{
                Shell::{
                    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                    Shell_NotifyIconW,
                },
                WindowsAndMessaging::{
                    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, IDI_APPLICATION,
                    LoadIconW, MF_STRING, MSG, RegisterClassW, SetForegroundWindow,
                    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu,
                    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
                    WM_RBUTTONUP, WNDCLASSW,
                },
            },
        },
        core::PCWSTR,
    };

    const WM_TRAY: u32 = WM_APP + 1;
    const ID_OPEN: usize = 1001;
    const ID_COPY: usize = 1002;
    const ID_QUIT: usize = 1003;

    static PROXY: OnceLock<tao::event_loop::EventLoopProxy<TrayEvent>> = OnceLock::new();
    let _ = PROXY.set(proxy);

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_TRAY {
            let event = (lparam.0 & 0xffff) as u32;
            if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                if let Some(p) = PROXY.get() {
                    let _ = p.send_event(TrayEvent::Open);
                }
                return LRESULT(0);
            }
            if event == WM_RBUTTONUP {
                unsafe {
                    if let Ok(menu) = CreatePopupMenu() {
                        let open_lbl: Vec<u16> = "Open RemoteDeck\0".encode_utf16().collect();
                        let copy_lbl: Vec<u16> = "Copy Phone URL\0".encode_utf16().collect();
                        let quit_lbl: Vec<u16> = "Quit\0".encode_utf16().collect();
                        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN, PCWSTR(open_lbl.as_ptr()));
                        let _ = AppendMenuW(menu, MF_STRING, ID_COPY, PCWSTR(copy_lbl.as_ptr()));
                        let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, PCWSTR(quit_lbl.as_ptr()));

                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let _ = SetForegroundWindow(hwnd);
                        let cmd = TrackPopupMenu(
                            menu,
                            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
                            pt.x,
                            pt.y,
                            None,
                            hwnd,
                            None,
                        );
                        let _ = DestroyMenu(menu);
                        if let Some(p) = PROXY.get() {
                            match cmd.0 as usize {
                                ID_OPEN => {
                                    let _ = p.send_event(TrayEvent::Open);
                                }
                                ID_COPY => {
                                    let _ = p.send_event(TrayEvent::CopyUrl);
                                }
                                ID_QUIT => {
                                    let _ = p.send_event(TrayEvent::Quit);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                return LRESULT(0);
            }
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    std::thread::spawn(move || unsafe {
        let class_name: Vec<u16> = "RemoteDeckTrayClass\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(class_name.as_ptr()),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) else {
            return;
        };

        let icon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        let mut tip = [0u16; 128];
        for (i, ch) in "RemoteDeck".encode_utf16().enumerate() {
            if i < tip.len() - 1 {
                tip[i] = ch;
            }
        }

        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon,
            szTip: tip,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = DispatchMessageW(&msg);
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        let _ = DestroyWindow(hwnd);
    });
}

#[cfg(not(target_os = "windows"))]
pub fn spawn_tray(_proxy: tao::event_loop::EventLoopProxy<TrayEvent>) {}
