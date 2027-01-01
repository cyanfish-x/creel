use std::{cell::RefCell, collections::HashMap};
use tauri::{Emitter, PhysicalPosition, PhysicalSize, WebviewWindow};
use webview2_com::{take_pwstr, Microsoft::Web::WebView2::Win32::ICoreWebView2_13};
use windows_core::{Interface, PWSTR};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

const PROFILE: &str = "creel-browser-v1";

// Wry 视图和 COM 对象只在宿主 UI 线程创建、操作、释放。
thread_local! {
    static PAGES: RefCell<HashMap<u8, WebView>> = RefCell::new(HashMap::new());
}

fn check_profile(view: &WebView) -> windows_core::Result<bool> {
    // 在 UI 线程读回真实 Profile。旧运行时可能忽略创建参数。
    unsafe {
        let profile = view.webview().cast::<ICoreWebView2_13>()?.Profile()?;
        let mut name = PWSTR::null();
        profile.ProfileName(&mut name)?;
        Ok(take_pwstr(name) == PROFILE)
    }
}

type ResultBounds = Result<Option<[i32; 4]>, String>;

#[tauri::command]
pub(crate) async fn browser_probe(
    window: WebviewWindow,
    id: u8,
    action: String,
    bounds: [i32; 4],
    port: u16,
) -> ResultBounds {
    let [x, y, w, h] = bounds;
    let rect = wry::Rect {
        position: PhysicalPosition::new(x, y).into(),
        size: PhysicalSize::new(w.max(1) as u32, h.max(1) as u32).into(),
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let parent = window.clone();
    window
        .with_webview(move |native| {
            let result = (|| -> ResultBounds {
                let err = |e: wry::Error| e.to_string();
                if action == "create" {
                    let url = format!("http://127.0.0.1:{port}/probe/{id}");
                    let app = parent.clone();
                    // 只复用 WebView2 环境，不注册 Tauri 的 asset、IPC 或初始化脚本。
                    let view = WebViewBuilder::new()
                        .with_environment(native.environment())
                        .with_profile_name(PROFILE)
                        .with_focused(false)
                        .with_bounds(rect)
                        .with_permission_handler(|_| wry::PermissionResponse::Deny)
                        .with_download_started_handler(|_, _| false)
                        .with_navigation_handler(move |url| {
                            url == "about:blank"
                                || url.starts_with(&format!("http://127.0.0.1:{port}/"))
                        })
                        .with_new_window_req_handler(move |url, _| {
                            let _ = app.emit_to("main", "probe-popup", (id, url));
                            wry::NewWindowResponse::Deny
                        })
                        .build_as_child(&parent)
                        .map_err(err)?;
                    if !check_profile(&view).map_err(|e| e.to_string())? {
                        return Err("浏览器 Profile 未隔离".into());
                    }
                    view.load_url(&url).map_err(err)?;
                    PAGES.with_borrow_mut(|pages| pages.insert(id, view));
                    return Ok(None);
                }
                if action == "close" {
                    drop(PAGES.with_borrow_mut(|pages| pages.remove(&id)));
                    return Ok(None);
                }
                PAGES.with_borrow(|pages| {
                    let Some(view) = pages.get(&id) else {
                        return if action == "query" {
                            Ok(None)
                        } else {
                            Err("网页不存在".into())
                        };
                    };
                    match action.as_str() {
                        "query" => (),
                        "layout" => view.set_bounds(rect).map_err(err)?,
                        "hide" | "show" => {
                            let expected = action == "show";
                            view.set_visible(expected).map_err(err)?;
                            let mut visible = Default::default();
                            // 在控制器所属线程同步读取输出参数。
                            unsafe { view.controller().IsVisible(&mut visible) }
                                .map_err(|e| e.to_string())?;
                            if visible.as_bool() != expected {
                                return Err("可见性不符".into());
                            }
                        }
                        _ => return Err(action),
                    }
                    let bounds = view.bounds().map_err(err)?;
                    let p = bounds.position.to_physical::<i32>(1.0);
                    let s = bounds.size.to_physical::<u32>(1.0);
                    Ok(Some([p.x, p.y, s.width as i32, s.height as i32]))
                })
            })();
            let _ = tx.send(result);
        })
        .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())?
}
