//! All Wry and COM calls run on the main WebView's UI thread.
use serde::{Deserialize, Serialize};
use std::result::Result;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use tauri::{Emitter, PhysicalPosition, PhysicalSize, Url, WebviewWindow};
use webview2_com::{take_pwstr, Microsoft::Web::WebView2::Win32::*, *};
use windows_core::{Interface, PWSTR};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

const PROFILE: &str = "creel-browser-v1";

// 地址栏、重定向、子框架和新标签共用策略，保留 Tauri 内部主机。
fn allowed(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| {
                !matches!(
                    host.trim_end_matches('.'),
                    "asset.localhost" | "tauri.localhost" | "ipc.localhost"
                )
            })
            && url.username().is_empty()
            && url.password().is_none()
    })
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    host: String,
    id: String,
    generation: u64,
    revision: u64,
    requested: String,
    url: String,
    title: String,
    back: bool,
    forward: bool,
    loading: bool,
    error: String,
    crashed: bool,
    #[serde(skip)]
    navigation: u64,
}

#[derive(Clone)]
struct Events {
    main: WebviewWindow,
    state: Rc<RefCell<Snapshot>>,
}

impl Events {
    fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        let snapshot = {
            let mut s = self.state.borrow_mut();
            change(&mut s);
            s.revision += 1;
            s.clone()
        };
        let _ = self.main.emit_to("main", "browser-state", snapshot);
    }

    fn install(&self, view: &WebView) -> windows_core::Result<()> {
        let web = view.webview();
        let mut token = 0;
        // These callbacks own no reference to the child. Controller.Close releases them.
        unsafe {
            #[cfg(debug_assertions)]
            if crate::verify_root().is_some() {
                // Wry 注册下载策略在先，验证实例读回 WebView2 实际取消标志。
                let main = self.main.clone();
                web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                        if let Some(a) = args {
                            let mut cancelled = Default::default();
                            a.Cancel(&mut cancelled)?;
                            let _ = main.emit_to(
                                "main",
                                "browser-verified-download",
                                cancelled.as_bool(),
                            );
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            web.cast::<ICoreWebView2_18>()?
                .add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                        if let Some(a) = args {
                            a.SetCancel(true)?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            web.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(a) = args {
                        let mut uri = PWSTR::null();
                        a.Uri(&mut uri)?;
                        let url = take_pwstr(uri);
                        if !allowed(&url) && !matches!(url.as_str(), "about:blank" | "about:srcdoc")
                        {
                            a.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = self.clone();
            web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut uri = PWSTR::null();
                        a.Uri(&mut uri)?;
                        let url = take_pwstr(uri);
                        let mut id = 0;
                        a.NavigationId(&mut id)?;
                        let ok = allowed(&url);
                        if !ok {
                            a.SetCancel(true)?;
                        }
                        e.update(|s| {
                            s.navigation = id;
                            s.requested = url;
                            s.loading = ok;
                            s.error = if ok { String::new() } else { "blocked".into() };
                        });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = self.clone();
            web.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut id = 0;
                        let mut success = Default::default();
                        let mut status = Default::default();
                        a.NavigationId(&mut id)?;
                        a.IsSuccess(&mut success)?;
                        a.WebErrorStatus(&mut status)?;
                        let mut http = 0;
                        a.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?
                            .HttpStatusCode(&mut http)?;
                        e.update(|s| s.complete(id, success.as_bool() || http >= 400, status));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = self.clone();
            web.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |web, _| {
                    if let Some(web) = web {
                        let mut value = PWSTR::null();
                        web.Source(&mut value)?;
                        let url = take_pwstr(value);
                        if allowed(&url) {
                            e.update(|s| s.url = url);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = self.clone();
            web.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |web, _| {
                    if let Some(web) = web {
                        let (mut back, mut forward) = (Default::default(), Default::default());
                        web.CanGoBack(&mut back)?;
                        web.CanGoForward(&mut forward)?;
                        e.update(|s| {
                            s.back = back.as_bool();
                            s.forward = forward.as_bool()
                        });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = self.clone();
            web.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |web, _| {
                    if let Some(web) = web {
                        let mut title = PWSTR::null();
                        web.DocumentTitle(&mut title)?;
                        e.update(|s| s.title = take_pwstr(title));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = self.clone();
            web.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                    let mut kind = Default::default();
                    let Some(args) = args else { return Ok(()) };
                    args.ProcessFailedKind(&mut kind)?;
                    if !matches!(
                        kind,
                        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                            | COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                    ) {
                        return Ok(());
                    }
                    e.update(|s| {
                        s.loading = false;
                        if !s.url.is_empty() && s.error.is_empty() {
                            s.requested = s.url.clone();
                        }
                        s.crashed = true;
                        s.error = "crashed".into()
                    });
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }
}

impl Snapshot {
    fn complete(&mut self, id: u64, ok: bool, status: COREWEBVIEW2_WEB_ERROR_STATUS) {
        if self.navigation != id || self.crashed {
            return;
        }
        self.loading = false;
        if !ok
            && status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
            && self.error.is_empty()
        {
            self.error = "failed".into();
        }
    }
}

struct Page {
    focused: Rc<Cell<bool>>,
    view: WebView,
    events: Events,
}

fn create(
    main: WebviewWindow,
    env: ICoreWebView2Environment,
    initial: Snapshot,
) -> Result<Page, String> {
    let events = Events {
        main: main.clone(),
        state: Rc::new(RefCell::new(initial)),
    };
    let popup = events.clone();
    // WebView2 的弹窗事件不提供请求方法。只转交可信点击的普通链接，
    // 不把表单、脚本弹窗或需要 opener 的新窗口转成 GET。
    let marker = format!("about:blank#{}:", uuid::Uuid::new_v4());
    let script = r#"document.addEventListener('click', event => {
        const a = event.target.closest?.('a[href]');
        if (!event.isTrusted || event.defaultPrevented || !a || a.target !== '_blank'
            || a.hasAttribute('download') || a.relList.contains('opener')) return;
        event.preventDefault();
        window.open('MARKER' + a.href, '_blank', 'noopener');
    });"#
        .replace("MARKER", &marker);
    let view = WebViewBuilder::new()
        .with_environment(env)
        .with_profile_name(PROFILE)
        .with_focused(false)
        .with_visible(false)
        .with_devtools(false)
        .with_initialization_script(script)
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_new_window_req_handler(move |uri, _| {
            if let Some(url) = uri.strip_prefix(&marker).filter(|url| allowed(url)) {
                let s = popup.state.borrow();
                let _ = popup.main.emit_to(
                    "main",
                    "browser-popup",
                    (&s.host, &s.id, s.generation, url),
                );
            }
            wry::NewWindowResponse::Deny
        })
        .build_as_child(&main)
        .map_err(err)?;
    let mut name = PWSTR::null();
    unsafe {
        view.webview()
            .cast::<ICoreWebView2_13>()
            .and_then(|w| w.Profile())
            .and_then(|p| p.ProfileName(&mut name))
            .map_err(|_| "profile")?;
        if take_pwstr(name) != PROFILE {
            return Err("profile".into());
        }
    }
    events.install(&view).map_err(err)?;
    let focused = Rc::new(Cell::new(false));
    let entered = focused.clone();
    let left = focused.clone();
    let mut token = 0;
    unsafe {
        view.controller()
            .add_GotFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    entered.set(true);
                    Ok(())
                })),
                &mut token,
            )
            .map_err(err)?;
        view.controller()
            .add_LostFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    left.set(false);
                    Ok(())
                })),
                &mut token,
            )
            .map_err(err)?;
    }
    Ok(Page {
        view,
        events,
        focused,
    })
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Default)]
struct Host {
    key: String,
    sequence: u64,
    tabs: HashMap<String, i64>,
    pages: HashMap<String, Page>,
    visible: Option<String>,
    retiring: Vec<Page>,
}

thread_local! { static HOST: RefCell<Host> = RefCell::default(); }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Request {
    host: String,
    sequence: u64,
    tabs: Option<HashMap<String, i64>>,
    target: Option<String>,
    bounds: Option<[i32; 4]>,
    action: Option<String>,
    project: Option<i64>,
    generation: Option<u64>,
    url: Option<String>,
}

pub(crate) fn shutdown() {
    HOST.with(|cell| {
        if let Ok(mut host) = cell.try_borrow_mut() {
            *host = Host::default();
        }
    });
}

impl Host {
    fn hide(&mut self) -> Result<(), String> {
        if let Some(page) = self.visible.as_ref().and_then(|id| self.pages.get(id)) {
            if !page.events.state.borrow().crashed && page.focused.get() {
                page.events
                    .main
                    .with_webview(|main| unsafe {
                        let _ = main
                            .controller()
                            .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    })
                    .map_err(err)?;
            }
            if let Err(error) = page.view.set_visible(false) {
                if !page.events.state.borrow().crashed {
                    return Err(err(error));
                }
            }
        }
        self.visible = None;
        Ok(())
    }

    fn sync(&mut self, r: Request) -> Result<(), String> {
        // Revoke ownership before closing. Keep failed controllers for the next cleanup.
        let mut cleanup_error = None;
        let membership = r.tabs.is_some();
        if let Some(tabs) = r.tabs {
            if self
                .visible
                .as_ref()
                .is_some_and(|id| tabs.get(id) != self.tabs.get(id))
            {
                self.hide()?
            }
            let retired = self
                .pages
                .extract_if(|id, _| tabs.get(id) != self.tabs.get(id));
            self.retiring.extend(retired.map(|(_, page)| page));
            self.tabs = tabs;
        }
        self.retiring
            .retain(|page| match unsafe { page.view.controller().Close() } {
                Ok(()) => false,
                Err(error) => {
                    cleanup_error = Some(err(error));
                    true
                }
            });
        if let Some(error) = cleanup_error {
            return Err(error);
        }

        if membership {
            return Ok(());
        }
        if self.visible != r.target || r.bounds.is_none() {
            self.hide()?
        }
        if let (Some(id), Some([x, y, w, h])) = (r.target, r.bounds) {
            let Some(page) = self.pages.get(&id) else {
                return Ok(());
            };
            if w <= 0
                || h <= 0
                || page.events.state.borrow().crashed
                || !page.events.state.borrow().error.is_empty()
            {
                return self.hide();
            }
            page.view
                .set_bounds(wry::Rect {
                    position: PhysicalPosition::new(x, y).into(),
                    size: PhysicalSize::new(w as u32, h as u32).into(),
                })
                .map_err(err)?;
            if self.visible.is_none() {
                page.view.set_visible(true).map_err(err)?;
                self.visible = Some(id);
            }
        }
        Ok(())
    }
}

fn run(
    main: WebviewWindow,
    env: ICoreWebView2Environment,
    r: Request,
) -> Result<Option<Snapshot>, String> {
    HOST.with(|cell| {
        let mut host = cell.try_borrow_mut().map_err(|_| "busy")?;
        if r.action.as_deref() == Some("attach") {
            host.hide()?;
            *host = Host {
                key: r.host,
                ..Default::default()
            };
            return Ok(None);
        }
        if host.key != r.host || r.sequence <= host.sequence {
            return Err("stale".into());
        }
        host.sequence = r.sequence;
        let Some(action) = r.action.as_deref() else {
            host.sync(r)?;
            #[cfg(debug_assertions)]
            if crate::verify_root().is_some() {
                let mut visible = Vec::new();
                for (id, page) in &host.pages {
                    let mut shown = Default::default();
                    unsafe { page.view.controller().IsVisible(&mut shown) }.map_err(err)?;
                    if shown.as_bool() {
                        let rect = page.view.bounds().map_err(err)?;
                        let p = rect.position.to_physical::<i32>(1.0);
                        let size = rect.size.to_physical::<u32>(1.0);
                        visible.push((id, p.x, p.y, size.width, size.height));
                    }
                }
                main.emit_to("main", "browser-verified-layout", visible)
                    .map_err(err)?;
            }
            return Ok(None);
        };
        let id = r.target.as_ref().ok_or("target")?;
        if r.project.is_none() || host.tabs.get(id) != r.project.as_ref() {
            return Err("ownership".into());
        }
        let generation = host
            .pages
            .get(id)
            .map_or(0, |p| p.events.state.borrow().generation);
        if Some(generation) != r.generation {
            return Err("generation".into());
        }
        if action == "navigate" {
            let url = r
                .url
                .as_deref()
                .filter(|url| allowed(url))
                .ok_or("blocked")?;
            if host
                .pages
                .get(id)
                .is_none_or(|p| p.events.state.borrow().crashed)
            {
                if host.visible.as_ref() == Some(id) {
                    host.hide()?
                }
                let initial = Snapshot {
                    host: r.host,
                    id: id.clone(),
                    generation: generation + 1,
                    ..Default::default()
                };
                let page = create(main, env, initial)?;
                page.events.update(|s| {
                    s.loading = true;
                    s.requested = url.into()
                });
                host.pages.insert(id.clone(), page);
            }
            let page = &host.pages[id];
            page.view.load_url(url).map_err(|error| {
                page.events.update(|s| {
                    s.loading = false;
                    s.error = "failed".into()
                });
                err(error)
            })?;
            return Ok(Some(page.events.state.borrow().clone()));
        }
        let page = host.pages.get(id).ok_or("missing")?;
        let web = page.view.webview();
        unsafe {
            match action {
                "back" => web.GoBack(),
                "forward" => web.GoForward(),
                "refresh" => web.Reload(),
                "dev" if host.visible.as_ref() == Some(id) => web.OpenDevToolsWindow(),
                _ => return Err("action".into()),
            }
            .map_err(err)?;
        }
        Ok(None)
    })
}

#[tauri::command]
pub(crate) async fn browser(
    window: WebviewWindow,
    request: Request,
) -> Result<Option<Snapshot>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let main = window.clone();
    window
        .with_webview(move |native| {
            let _ = tx.send(run(main, native.environment(), request));
        })
        .map_err(err)?;
    rx.await.map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_policy_checks_parsed_host_and_scheme() {
        for url in [
            "http://localhost:5173",
            "https://127.0.0.1",
            "http://[::1]",
            "https://example.org",
            "http://192.168.1.1",
            "http://intranet",
        ] {
            assert!(allowed(url), "{url}");
        }
        for url in [
            "file:///C:/",
            "javascript:alert(1)",
            "https://ASSET.localhost.:8080",
            "http://localhost@host.example",
            "https://asset.localhost/",
            "http://tauri.localhost",
            "http://ipc.localhost",
            "mailto:user@example.com",
            "data:text/html,hello",
        ] {
            assert!(!allowed(url), "{url}");
        }
    }

    #[test]
    fn stale_completion_and_cancellation_do_not_report_failure() {
        let mut state = Snapshot {
            navigation: 2,
            loading: true,
            ..Default::default()
        };
        state.complete(1, false, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT);
        assert!(state.loading);
        assert!(state.error.is_empty());
        state.complete(2, false, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED);
        assert!(!state.loading);
        assert!(state.error.is_empty());
        state.complete(2, false, COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT);
        assert_eq!(state.error, "failed");
    }
}
