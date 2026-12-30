use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{App, Manager, Monitor, PhysicalPosition, WebviewWindow, WindowEvent};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
    #[serde(default)]
    scale: Option<f64>,
    maximized: bool,
    background: Option<[u8; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WorkArea {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f64,
}

impl WorkArea {
    fn from_monitor(monitor: &Monitor) -> Option<Self> {
        let scale = monitor.scale_factor();
        let area = monitor.work_area();
        if !scale.is_finite() || scale <= 0.0 || area.size.width == 0 || area.size.height == 0 {
            return None;
        }
        Some(Self {
            x: area.position.x,
            y: area.position.y,
            width: area.size.width as i32,
            height: area.size.height as i32,
            scale,
        })
    }

    fn logical_size(self) -> (f64, f64) {
        (self.width as f64 / self.scale, self.height as f64 / self.scale)
    }
}

pub struct Layout {
    path: PathBuf,
    placement: Mutex<Placement>,
    pub initial_pos: PhysicalPosition<i32>,
    pub work_area: Option<(i32, i32, i32, i32)>,
}

impl Layout {
    pub fn set_background(&self, rgb: [u8; 3]) {
        if let Ok(mut p) = self.placement.lock() {
            p.background = Some(rgb);
        }
    }

    pub fn save(&self) {
        let Ok(p) = self.placement.lock() else { return };
        let Ok(bytes) = serde_json::to_vec(&*p) else { return };
        if let Err(err) = write_atomic(&self.path, &bytes) {
            eprintln!("window layout: {err}");
        }
    }
}

fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    if let Err(err) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn overlap_area(saved: Placement, area: WorkArea) -> i64 {
    let scale = saved
        .scale
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(area.scale);
    let w = if saved.width.is_finite() && saved.width > 0.0 {
        (saved.width * scale).round().clamp(1.0, i32::MAX as f64) as i64
    } else {
        1
    };
    let h = if saved.height.is_finite() && saved.height > 0.0 {
        (saved.height * scale).round().clamp(1.0, i32::MAX as f64) as i64
    } else {
        1
    };
    let left = i64::from(saved.x).max(i64::from(area.x));
    let top = i64::from(saved.y).max(i64::from(area.y));
    let right = (i64::from(saved.x) + w).min(i64::from(area.x) + i64::from(area.width));
    let bottom = (i64::from(saved.y) + h).min(i64::from(area.y) + i64::from(area.height));
    (right - left).max(0) * (bottom - top).max(0)
}

fn sanitize_dim(value: f64, fallback: f64, min_allowed: f64, max_allowed: f64) -> f64 {
    let base = if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    };
    base.clamp(min_allowed, max_allowed)
}

fn resolve_placement(
    saved: Option<Placement>,
    monitors: &[WorkArea],
    primary: WorkArea,
    min_width: f64,
    min_height: f64,
) -> (Placement, WorkArea) {
    // Windows 无边框/带阴影窗口贴边时左上角常出现 -7px 之类轻微负偏移，
    // 按窗口矩形与各显示器工作区的最大交集匹配，避免误判为原显示器已移除。
    let matched = saved.and_then(|p| {
        monitors
            .iter()
            .copied()
            .filter_map(|area| {
                let score = overlap_area(p, area);
                (score > 0).then_some((score, area))
            })
            .max_by_key(|(score, _)| *score)
            .map(|(_, area)| area)
    });
    let restore = matched.is_some();
    let area = matched.unwrap_or(primary);
    let (work_w, work_h) = area.logical_size();
    let min_w = if min_width.is_finite() && min_width > 0.0 {
        min_width.min(work_w)
    } else {
        0.0
    };
    let min_h = if min_height.is_finite() && min_height > 0.0 {
        min_height.min(work_h)
    } else {
        0.0
    };
    let default_w = (work_w * 0.85).round().min(1600.0).clamp(min_w, work_w);
    let default_h = (work_h * 0.85).round().min(1000.0).clamp(min_h, work_h);
    let mut p = saved.unwrap_or(Placement {
        x: 0,
        y: 0,
        width: default_w,
        height: default_h,
        scale: Some(area.scale),
        maximized: false,
        background: None,
    });
    p.width = sanitize_dim(p.width, default_w, min_w, work_w);
    p.height = sanitize_dim(p.height, default_h, min_h, work_h);
    let dx = ((work_w - p.width) * area.scale).floor().max(0.0) as i32;
    let dy = ((work_h - p.height) * area.scale).floor().max(0.0) as i32;
    p.x = if restore {
        p.x.clamp(area.x, area.x.saturating_add(dx))
    } else {
        area.x.saturating_add(dx / 2)
    };
    p.y = if restore {
        p.y.clamp(area.y, area.y.saturating_add(dy))
    } else {
        area.y.saturating_add(dy / 2)
    };
    p.scale = Some(area.scale);
    (p, area)
}

pub fn prepare(
    app: &App,
    root: Option<PathBuf>,
    config: &mut tauri::utils::config::WindowConfig,
) -> tauri::Result<()> {
    // 首次启动使用默认浅色面板，后续在 WebView 首帧前恢复上次保存的底色。
    config.background_color = Some(tauri::window::Color(246, 246, 246, 255));
    let Some(path) = root.map(|r| r.join("window.json")) else {
        return Ok(());
    };
    let saved: Option<Placement> = fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    if let Some([r, g, b]) = saved.and_then(|p| p.background) {
        config.background_color = Some(tauri::window::Color(r, g, b, 255));
    }
    let monitors: Vec<WorkArea> = app
        .available_monitors()?
        .iter()
        .filter_map(WorkArea::from_monitor)
        .collect();
    let Some(primary) = app.primary_monitor()?.as_ref().and_then(WorkArea::from_monitor) else {
        return Ok(());
    };
    let (p, area) = resolve_placement(
        saved,
        &monitors,
        primary,
        config.min_width.unwrap_or_default(),
        config.min_height.unwrap_or_default(),
    );
    config.center = false;
    // 不把物理像素直接除以单屏 scale 写入 WindowConfig，避免混合 DPI 偏移；
    // 物理位置在窗口创建后通过 PhysicalPosition 精确应用。
    config.x = None;
    config.y = None;
    config.width = p.width;
    config.height = p.height;
    config.maximized = p.maximized;
    app.manage(Layout {
        path,
        placement: Mutex::new(p),
        initial_pos: PhysicalPosition::new(p.x, p.y),
        work_area: Some((area.x, area.y, area.width, area.height)),
    });
    Ok(())
}

pub fn apply_initial_position(window: &WebviewWindow) {
    let Some(layout) = window.try_state::<Layout>() else {
        return;
    };
    let maximized = match layout.placement.lock() {
        Ok(p) => p.maximized,
        Err(_) => return,
    };
    if !maximized {
        let _ = window.set_position(layout.initial_pos);
    }
}

// Windows 在最大化过程中先发送移动事件，再发送尺寸事件。
// 读取系统当前显示状态，避免把过渡时的边界当作普通窗口位置。
#[cfg(windows)]
fn display_state(window: &WebviewWindow) -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsZoomed};
    let hwnd = window.hwnd().ok()?.0;
    unsafe { (IsIconic(hwnd) == 0).then(|| IsZoomed(hwnd) != 0) }
}

#[cfg(not(windows))]
fn display_state(window: &WebviewWindow) -> Option<bool> {
    if window.is_minimized().ok()? {
        None
    } else {
        window.is_maximized().ok()
    }
}

pub fn track(window: &WebviewWindow) {
    let w = window.clone();
    window.on_window_event(move |event| {
        let Some(layout) = w.try_state::<Layout>() else {
            return;
        };
        match event {
            WindowEvent::CloseRequested { .. } => layout.save(),
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                let (Some(max), Ok(pos), Ok(size), Ok(scale)) = (
                    display_state(&w),
                    w.outer_position(),
                    w.inner_size(),
                    w.scale_factor(),
                ) else {
                    return;
                };
                if !scale.is_finite() || scale <= 0.0 {
                    return;
                }
                let Ok(mut p) = layout.placement.lock() else { return };
                p.maximized = max;
                if !max && size.width > 0 && size.height > 0 {
                    let logical = size.to_logical::<f64>(scale);
                    p.x = pos.x;
                    p.y = pos.y;
                    p.width = logical.width;
                    p.height = logical.height;
                    p.scale = Some(scale);
                }
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: i32, y: i32, width: i32, height: i32, scale: f64) -> WorkArea {
        WorkArea { x, y, width, height, scale }
    }

    #[test]
    fn first_launch_centers_and_caps_size() {
        let primary = area(0, 0, 2560, 1400, 1.0);
        let (p, chosen) = resolve_placement(None, &[primary], primary, 800.0, 560.0);
        assert_eq!(chosen, primary);
        assert_eq!(p.width, 1600.0);
        assert_eq!(p.height, 1000.0);
        assert_eq!(p.x, 480);
        assert_eq!(p.y, 200);
        assert!(!p.maximized);
    }

    #[test]
    fn snapped_negative_border_offset_stays_on_original_monitor() {
        let primary = area(0, 0, 1920, 1040, 1.0);
        let saved = Placement {
            x: -7,
            y: -4,
            width: 1000.0,
            height: 700.0,
            scale: Some(1.0),
            maximized: false,
            background: None,
        };
        let (p, chosen) = resolve_placement(Some(saved), &[primary], primary, 800.0, 560.0);
        assert_eq!(chosen, primary);
        assert_eq!(p.x, 0);
        assert_eq!(p.y, 0);
        assert_eq!(p.width, 1000.0);
        assert_eq!(p.height, 700.0);
    }

    #[test]
    fn mixed_dpi_secondary_monitor_preserves_physical_position() {
        let primary = area(0, 0, 1920, 1040, 1.0);
        let secondary = area(1920, 0, 2880, 1620, 1.5);
        let saved = Placement {
            x: 2100,
            y: 120,
            width: 1200.0,
            height: 800.0,
            scale: Some(1.5),
            maximized: false,
            background: None,
        };
        let (p, chosen) =
            resolve_placement(Some(saved), &[primary, secondary], primary, 800.0, 560.0);
        assert_eq!(chosen, secondary);
        assert_eq!(p.x, 2100);
        assert_eq!(p.y, 120);
        assert_eq!(p.scale, Some(1.5));
    }

    #[test]
    fn disconnected_monitor_falls_back_to_primary_center() {
        let primary = area(0, 0, 1920, 1040, 1.0);
        let saved = Placement {
            x: 3200,
            y: 100,
            width: 1000.0,
            height: 700.0,
            scale: Some(1.0),
            maximized: false,
            background: None,
        };
        let (p, chosen) = resolve_placement(Some(saved), &[primary], primary, 800.0, 560.0);
        assert_eq!(chosen, primary);
        assert_eq!(p.x, 460);
        assert_eq!(p.y, 170);
    }

    #[test]
    fn invalid_and_oversized_dimensions_clamp_safely() {
        let tiny = area(0, 0, 640, 480, 1.0);
        let saved = Placement {
            x: 0,
            y: 0,
            width: f64::NAN,
            height: 9999.0,
            scale: Some(1.0),
            maximized: false,
            background: None,
        };
        let (p, _) = resolve_placement(Some(saved), &[tiny], tiny, 800.0, 560.0);
        assert_eq!(p.width, 640.0);
        assert_eq!(p.height, 480.0);
        assert_eq!(p.x, 0);
        assert_eq!(p.y, 0);
    }

    #[test]
    fn atomic_save_writes_valid_json_without_leftover_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        let saved = Placement {
            x: 120,
            y: 80,
            width: 1280.0,
            height: 720.0,
            scale: Some(1.25),
            maximized: true,
            background: Some([23, 25, 30]),
        };
        write_atomic(&path, &serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        let decoded: Placement = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(decoded, saved);
    }

    #[test]
    fn legacy_json_without_scale_deserializes() {
        let raw = r#"{"x":10,"y":20,"width":1000,"height":700,"maximized":false}"#;
        let decoded: Placement = serde_json::from_str(raw).unwrap();
        assert_eq!(decoded.scale, None);
        assert_eq!(decoded.background, None);
    }
}
