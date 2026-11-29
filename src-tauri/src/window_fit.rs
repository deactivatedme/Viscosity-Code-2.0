use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow, utils::config::WindowConfig};

pub(crate) fn fit(window: &WebviewWindow, config: &WindowConfig) -> tauri::Result<()> {
    let Some(monitor) = window.current_monitor()?.or(window.primary_monitor()?) else {
        return window.show();
    };
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let to_px = |size: f64| (size * scale).round().max(1.0) as u32;
    let outer = window.outer_size()?;
    let inner = window.inner_size()?;
    let chrome_w = outer.width.saturating_sub(inner.width);
    let chrome_h = outer.height.saturating_sub(inner.height);
    let margin = to_px(12.0).saturating_mul(2);
    let available_w = work.size.width.saturating_sub(margin + chrome_w).max(1);
    let available_h = work.size.height.saturating_sub(margin + chrome_h).max(1);
    let width = to_px(config.width).min(available_w);
    let height = to_px(config.height).min(available_h);
    let minimum = match (config.min_width, config.min_height) {
        (Some(w), Some(h)) if to_px(w) <= available_w && to_px(h) <= available_h => {
            Some(PhysicalSize::new(to_px(w), to_px(h)))
        }
        _ => None,
    };
    window.set_min_size(minimum)?;
    window.set_size(PhysicalSize::new(width, height))?;
    window.set_position(PhysicalPosition::new(
        work.position.x + work.size.width.saturating_sub(width + chrome_w) as i32 / 2,
        work.position.y + work.size.height.saturating_sub(height + chrome_h) as i32 / 2,
    ))?;
    window.show()
}
