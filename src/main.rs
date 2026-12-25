#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod app_icon;
mod discord;
mod discord_config;
mod discord_ipc;
mod layout;
mod media;
mod protocol;
mod server;
mod tray;
mod windows_list;

use std::{net::SocketAddr, sync::Arc};

use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::ControlFlow,
    window::WindowBuilder,
};
use tokio::sync::{RwLock, broadcast, oneshot};
use wry::WebViewBuilder;

fn main() {
    let Some(_instance_guard) = acquire_single_instance() else {
        return;
    };

    let network_path = layout::resolve_persistent_path("network.json");
    let network_cfg = server::load_network_config(&network_path);
    let port = network_cfg.port;
    let scheme = "http";
    let editor_url = format!("{scheme}://127.0.0.1:{port}/editor");

    let (ready_tx, ready_rx) = oneshot::channel::<Result<(), String>>();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let editor_url_srv = editor_url.clone();
    let server_thread = std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                let _ = ready_tx.send(Err(format!("Failed to start runtime: {e}")));
                return;
            }
        };

        rt.block_on(async move {
            let layout_path = layout::resolve_persistent_path("layout.json");
            let auth_path = layout::resolve_persistent_path("auth.json");
            let discord_path = layout::resolve_persistent_path("discord.json");
            let initial_layout = layout::load_layout(&layout_path);
            let auth_token = server::load_or_create_token(&auth_path);
            let (tx, _) = broadcast::channel::<String>(64);

            let discord_handle = discord::DiscordHandle::spawn(discord_path.clone(), tx.clone());
            let media_handle = media::MediaHandle::spawn(tx.clone());
            let windows_handle = windows_list::WindowsHandle::spawn(tx.clone());

            let state = server::AppState {
                layout: Arc::new(RwLock::new(initial_layout)),
                layout_path: layout_path.clone(),
                auth_token: Arc::new(RwLock::new(auth_token)),
                auth_path,
                clients: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
                revoked: Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
                discord_path,
                network: Arc::new(RwLock::new(network_cfg)),
                network_path,
                bound_port: port,
                editor_url: editor_url_srv.clone(),
                tx,
                discord: discord_handle,
                media: media_handle,
                windows: windows_handle,
            };

            let addr = SocketAddr::from(([0, 0, 0, 0], port));
            let listener = match tokio::net::TcpListener::bind(addr).await {
                Ok(l) => l,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("Port {port} unavailable: {e}")));
                    return;
                }
            };

            let _ = ready_tx.send(Ok(()));

            // Keep console output useful when running debug builds from a terminal
            #[cfg(debug_assertions)]
            {
                println!("RemoteDeck (PID: {})", std::process::id());
                println!("Host Editor : {editor_url_srv}");
                println!("Layout File : {}", layout_path.display());
            }

            // Stop accepting immediately on quit; dropping the serve future aborts idle keep-alive connections.
            let serve = async {
                let _ = axum::serve(
                    listener,
                    server::router(state).into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await;
            };
            tokio::select! {
                _ = serve => {}
                _ = shutdown_rx => {}
            }
        });
    });

    if let Ok(Err(err)) = ready_rx.blocking_recv() {
        show_error_dialog("RemoteDeck", &err);
        let _ = server_thread.join();
        return;
    }

    let event_loop =
        tao::event_loop::EventLoopBuilder::<tray::TrayEvent>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("RemoteDeck")
        .with_inner_size(LogicalSize::new(1360.0, 860.0))
        .with_min_inner_size(LogicalSize::new(880.0, 600.0))
        .with_window_icon(app_icon::window_icon())
        .build(&event_loop)
        .expect("failed to create RemoteDeck window");

    let webview = WebViewBuilder::new()
        .with_url(&editor_url)
        .with_background_color((12, 15, 20, 255))
        .build(&window)
        .expect("failed to create WebView2 view");

    tray::spawn_tray(event_loop.create_proxy());

    let mut shutdown_tx = Some(shutdown_tx);
    let mut server_thread = Some(server_thread);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // Hide to system tray so connected phones stay active.
                window.set_visible(false);
            }
            Event::UserEvent(tray::TrayEvent::Open) => {
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(tray::TrayEvent::CopyUrl) => {
                // Open Connect Phone modal so user can copy or scan the latest token URL.
                window.set_visible(true);
                window.set_focus();
                let _ = webview.evaluate_script("document.getElementById('connect-btn')?.click();");
            }
            Event::UserEvent(tray::TrayEvent::Quit) => {
                if let Some(tx) = shutdown_tx.take() {
                    let _ = tx.send(());
                }
                if let Some(handle) = server_thread.take() {
                    let _ = handle.join();
                }
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

#[cfg(target_os = "windows")]
fn show_error_dialog(title: &str, message: &str) {
    use windows::{
        Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
        core::PCWSTR,
    };
    let mut title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let mut msg_w: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(msg_w.as_mut_ptr()),
            PCWSTR(title_w.as_mut_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(target_os = "windows"))]
fn show_error_dialog(title: &str, message: &str) {
    eprintln!("{title}: {message}");
}

#[cfg(target_os = "windows")]
struct SingleInstanceGuard(windows::Win32::Foundation::HANDLE);

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(target_os = "windows")]
fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    use windows::{
        Win32::{
            Foundation::{ERROR_ALREADY_EXISTS, GetLastError},
            System::Threading::CreateMutexW,
            UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow},
        },
        core::PCWSTR,
    };

    let mutex_name: Vec<u16> = r"Local\RemoteDeckSingleInstance"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) }.ok()?;
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_exists {
        unsafe {
            let title: Vec<u16> = "RemoteDeck"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            let _ = windows::Win32::Foundation::CloseHandle(handle);
        }
        return None;
    }
    Some(SingleInstanceGuard(handle))
}

#[cfg(not(target_os = "windows"))]
fn acquire_single_instance() -> Option<()> {
    Some(())
}
