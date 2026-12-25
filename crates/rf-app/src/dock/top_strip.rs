//! Full-width GNOME/Fedora-style top bar strip for `dock_split_top_bar`.
//!
//! Draws a thin, permanent top bar across the primary monitor with the live date & clock centered in the middle
//! (clickable to open the Dock's Calendar panel), positioned behind the `left` (Start/search) and `right` (tray/status)
//! islands so all three read as one seamless top bar.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::*;
use rf_win::dock::layout::{self, Rect};

use super::host::MonId;
use crate::settings::Settings;

/// Logical height of the GNOME top strip when `dock_split_top_bar` is enabled.
/// Matches a slim GNOME/Fedora top bar (28 logical px).
pub const STRIP_H: f32 = 28.0;

static OPENING: AtomicBool = AtomicBool::new(false);

struct StripState {
    window: AnyWindowHandle,
    hwnd: isize,
    mon_rect: Rect,
    top_h: i32,
    above: [Option<isize>; 2],
    visible: bool,
}

impl Global for StripState {}

struct TopStripView {
    label: String,
    dark: bool,
}

impl TopStripView {
    fn current_label() -> String {
        chrono::Local::now().format("%a %-d %b   %H:%M").to_string()
    }

    fn new(dark: bool, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let ok = this.update(cx, |me, cx| {
                    let next = Self::current_label();
                    if next != me.label {
                        me.label = next;
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { label: Self::current_label(), dark }
    }
}

impl Render for TopStripView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, border, text, hover_bg) = if self.dark {
            (rgba(0x141418f2), rgba(0xffffff1a), rgba(0xf4f4f6ff), rgba(0xffffff1a))
        } else {
            (rgba(0xf4f4f6f2), rgba(0x00000018), rgba(0x18181bff), rgba(0x00000012))
        };
        let label = self.label.clone();
        div()
            .size_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .bg(bg)
            .border_b_1()
            .border_color(border)
            .text_color(text)
            .child(
                div()
                    .id("gnome-top-clock")
                    .px(px(10.0))
                    .py(px(2.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label)
                    .on_click(|_, _, cx| {
                        super::right::open_calendar(MonId::HOME, cx);
                    }),
            )
    }
}

/// Device-px height of the slim GNOME top bar on the primary monitor.
pub fn bar_height_px(scale: f32, _side_factor: f32) -> i32 {
    layout::px(STRIP_H, scale).max(24)
}

#[cfg(windows)]
mod zguard {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, GWLP_WNDPROC, MINMAXINFO, SetWindowLongPtrW, WINDOWPOS, WM_GETMINMAXINFO, WM_MOUSEACTIVATE, WM_WINDOWPOSCHANGING, WNDPROC,
    };

    const MA_NOACTIVATE: isize = 3;
    static ORIG_PROC: AtomicIsize = AtomicIsize::new(0);
    static ISLAND_ABOVE_0: AtomicIsize = AtomicIsize::new(0);
    static ISLAND_ABOVE_1: AtomicIsize = AtomicIsize::new(0);
    static INSTALLED_HWND: AtomicIsize = AtomicIsize::new(0);

    pub fn set_islands(above: [Option<isize>; 2]) {
        ISLAND_ABOVE_0.store(above[0].unwrap_or(0), Ordering::SeqCst);
        ISLAND_ABOVE_1.store(above[1].unwrap_or(0), Ordering::SeqCst);
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_MOUSEACTIVATE {
            return LRESULT(MA_NOACTIVATE);
        }
        if msg == WM_GETMINMAXINFO && lparam.0 != 0 {
            let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            mmi.ptMaxTrackSize.x = 16384;
            mmi.ptMaxSize.x = 16384;
            return LRESULT(0);
        }
        if msg == WM_WINDOWPOSCHANGING && lparam.0 != 0 {
            let wp = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
            let a0 = ISLAND_ABOVE_0.load(Ordering::SeqCst);
            let a1 = ISLAND_ABOVE_1.load(Ordering::SeqCst);
            let anchor = if a1 != 0 { a1 } else { a0 };
            if anchor != 0 {
                wp.hwndInsertAfter = HWND(anchor as *mut _);
            }
        }
        let orig = ORIG_PROC.load(Ordering::SeqCst);
        let orig_fn: WNDPROC = unsafe { std::mem::transmute(orig) };
        unsafe { CallWindowProcW(orig_fn, hwnd, msg, wparam, lparam) }
    }

    pub fn install(hwnd: isize) {
        if INSTALLED_HWND.swap(hwnd, Ordering::SeqCst) == hwnd {
            return;
        }
        unsafe {
            let old = SetWindowLongPtrW(HWND(hwnd as *mut _), GWLP_WNDPROC, proc as *const () as usize as isize);
            ORIG_PROC.store(old, Ordering::SeqCst);
        }
    }

    pub fn reset() {
        INSTALLED_HWND.store(0, Ordering::SeqCst);
        ISLAND_ABOVE_0.store(0, Ordering::SeqCst);
        ISLAND_ABOVE_1.store(0, Ordering::SeqCst);
    }
}

#[cfg(windows)]
fn place_strip(hwnd: isize, mon_rect: Rect, top_h: i32, above: [Option<isize>; 2], visible: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    zguard::set_islands(above);
    zguard::install(hwnd);
    let h = HWND(hwnd as *mut _);
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let want = (ex | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) & !0x0004_0000;
        if want != ex {
            SetWindowLongPtrW(h, GWL_EXSTYLE, want as isize);
        }
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), mon_rect.left - 24, mon_rect.top, mon_rect.width().max(1) + 48, top_h.max(1), SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        // Disable Windows 11 DWM rounded corners so the top bar sits flush edge-to-edge with the screen.
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_DONOTROUND: u32 = 1;
        let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            h,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(DWMWA_WINDOW_CORNER_PREFERENCE as i32),
            &DWMWCP_DONOTROUND as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = ShowWindow(h, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        if visible {
            // Keep both left and right islands strictly above the full-width top strip.
            for opt in above.into_iter().flatten() {
                let _ = SetWindowPos(HWND(opt as *mut _), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
    }
}

/// Ensures the top strip exists (or hides/closes it) to match `dock_split_top_bar`, fullscreen state, and monitor geometry.
pub fn sync(mon_rect: Rect, scale: f32, side_factor: f32, dark: bool, fullscreen: bool, above: [Option<isize>; 2], cx: &mut App) {
    let enabled = cx.try_global::<Settings>().is_some_and(|s| s.dock_split_top_bar && s.dock_position.edge() == layout::DockEdge::Bottom);
    if !enabled {
        stop(cx);
        return;
    }
    let top_h = bar_height_px(scale, side_factor);
    let visible = !fullscreen;

    if let Some(hwnd) = cx.try_global::<StripState>().map(|s| s.hwnd) {
        let s = cx.global_mut::<StripState>();
        s.mon_rect = mon_rect;
        s.top_h = top_h;
        s.above = above;
        s.visible = visible;
        #[cfg(windows)]
        place_strip(hwnd, mon_rect, top_h, above, visible);
        return;
    }

    if OPENING.swap(true, Ordering::SeqCst) {
        return;
    }

    // Open on a fresh executor tick outside any active App borrow to avoid GPUI RefCell collisions.
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(16)).await;
        let _ = cx.update(|cx| {
            let bounds = Bounds {
                origin: point(px((mon_rect.left - 24) as f32 / scale), px(mon_rect.top as f32 / scale)),
                size: size(px((mon_rect.width() + 48) as f32 / scale), px(top_h as f32 / scale)),
            };
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_decorations: Some(WindowDecorations::Client),
                window_background: WindowBackgroundAppearance::Opaque,
                focus: false,
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            };
            match cx.open_window_sync(opts, move |_, cx| cx.new(|cx| TopStripView::new(dark, cx))) {
                Ok(handle) => match handle.update(cx, |_, window, _| crate::look::window::hwnd_of(window)) {
                    Ok(hwnd) => {
                        log::info!("top_strip: opened hwnd=0x{hwnd:X} at [{},{},{},{}] ({}x{})", mon_rect.left, mon_rect.top, mon_rect.right, mon_rect.top + top_h, mon_rect.width(), top_h);
                        cx.set_global(StripState { window: handle.into(), hwnd, mon_rect, top_h, above, visible });
                        #[cfg(windows)]
                        place_strip(hwnd, mon_rect, top_h, above, visible);
                    }
                    Err(e) => log::error!("top_strip: failed to get hwnd: {e:#}"),
                },
                Err(e) => log::error!("top_strip: failed to open window: {e:#}"),
            }
            OPENING.store(false, Ordering::SeqCst);
        });
    })
    .detach();
}

/// Closes the top strip cleanly.
pub fn stop(cx: &mut App) {
    OPENING.store(false, Ordering::SeqCst);
    #[cfg(windows)]
    zguard::reset();
    let Some(window) = cx.try_global::<StripState>().map(|s| s.window) else {
        return;
    };
    let _ = window.update(cx, |_, window, _| window.remove_window());
    cx.remove_global::<StripState>();
}
