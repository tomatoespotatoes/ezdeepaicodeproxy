//! Tray icon: the way back to a minimised window, and the only place "quit"
//! actually means quit.
//!
//! The menu handler is installed on the tray's own event thread, because the
//! window can be minimised and idle when you click it — polling from the UI
//! loop would never run, which is exactly why the old build's tray looked dead.

use std::sync::{Arc, Mutex};

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    CopyUrl,
    Refresh,
    Quit,
}

pub struct Handles {
    show: MenuId,
    copy: MenuId,
    refresh: MenuId,
    quit: MenuId,
}

pub struct Tray {
    _icon: TrayIcon,
}

impl Tray {
    pub fn create(version: &str) -> Option<(Self, Handles)> {
        let menu = Menu::new();
        let show = MenuItem::new("Open dashboard", true, None);
        let copy = MenuItem::new("Copy OpenAI base URL", true, None);
        let refresh = MenuItem::new("Refresh now", true, None);
        let quit = MenuItem::new("Quit deeplane", true, None);
        let separator = PredefinedMenuItem::separator();

        menu.append_items(&[&show, &copy, &separator, &refresh, &separator, &quit])
            .ok()?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(format!("deeplane {version} — gateway running"))
            .with_icon(build_icon()?)
            .build()
            .ok()?;

        Some((
            Self { _icon: icon },
            Handles {
                show: show.id().clone(),
                copy: copy.id().clone(),
                refresh: refresh.id().clone(),
                quit: quit.id().clone(),
            },
        ))
    }

    /// Route menu clicks to the queue and, for "open", straight at the window.
    ///
    /// `send_viewport_cmd` is safe from another thread: it posts to the winit
    /// loop rather than touching the window. Doing it here rather than in
    /// `update` is the difference between the tray working and not.
    pub fn install(
        handles: Handles,
        ctx: egui::Context,
        queue: Arc<Mutex<Vec<TrayAction>>>,
    ) {
        let show = handles.show;
        let copy = handles.copy;
        let refresh = handles.refresh;
        let quit = handles.quit;

        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            let action = if event.id == show {
                Some(TrayAction::Show)
            } else if event.id == copy {
                Some(TrayAction::CopyUrl)
            } else if event.id == refresh {
                Some(TrayAction::Refresh)
            } else if event.id == quit {
                Some(TrayAction::Quit)
            } else {
                None
            };

            let Some(action) = action else { return };
            if action == TrayAction::Show {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            if let Ok(mut queue) = queue.lock() {
                queue.push(action);
            }
            ctx.request_repaint();
        })));
    }
}

/// A 32×32 ring in the accent colour, drawn in code so the binary ships no
/// asset files.
fn build_icon() -> Option<Icon> {
    const SIZE: u32 = 32;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let centre = (SIZE as f32 - 1.0) / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - centre;
            let dy = y as f32 - centre;
            let distance = (dx * dx + dy * dy).sqrt();
            let (r, g, b, a) = if (10.0..=13.6).contains(&distance) {
                (0x5B, 0x9D, 0xFF, 255)
            } else if distance < 6.0 {
                (0x0F, 0x13, 0x1A, 255)
            } else {
                (0, 0, 0, 0)
            };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).ok()
}
