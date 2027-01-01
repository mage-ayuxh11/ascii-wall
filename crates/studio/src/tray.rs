use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use core_render::PerformanceMode;
use eframe::egui;
use image::imageops::FilterType;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum TrayAction {
    OpenStudio,
    NextWallpaper,
    TogglePause,
    SetPowerMode(PerformanceMode),
    Quit,
}

pub struct StudioTray {
    _tray: TrayIcon,
    pause_item: CheckMenuItem,
    eco_item: CheckMenuItem,
    balanced_item: CheckMenuItem,
    smooth_item: CheckMenuItem,
}

impl StudioTray {
    /// Attempts to initialize the system tray icon. Non-fatal on sessions without an SNI watcher.
    pub fn try_init(
        ctx: &egui::Context,
        tx: mpsc::Sender<TrayAction>,
        initial_paused: bool,
        initial_mode: PerformanceMode,
    ) -> Option<Self> {
        let (rgba, width, height) = load_mascot_icon_rgba(32);
        let icon = match Icon::from_rgba(rgba, width, height) {
            Ok(ic) => ic,
            Err(err) => {
                log::warn!("failed to construct tray icon: {err}");
                return None;
            }
        };

        let open_item = MenuItem::with_id("open_studio", "Open Studio", true, None);
        let next_item = MenuItem::with_id("next_wallpaper", "Next Wallpaper", true, None);
        let pause_item = CheckMenuItem::with_id(
            "toggle_pause",
            if initial_paused {
                "Resume Wallpaper"
            } else {
                "Pause Wallpaper"
            },
            true,
            initial_paused,
            None,
        );

        let eco_item = CheckMenuItem::with_id(
            "power_eco",
            PerformanceMode::Eco.label(),
            true,
            initial_mode == PerformanceMode::Eco,
            None,
        );
        let balanced_item = CheckMenuItem::with_id(
            "power_balanced",
            PerformanceMode::Balanced.label(),
            true,
            initial_mode == PerformanceMode::Balanced,
            None,
        );
        let smooth_item = CheckMenuItem::with_id(
            "power_smooth",
            PerformanceMode::Smooth.label(),
            true,
            initial_mode == PerformanceMode::Smooth,
            None,
        );

        let power_submenu = Submenu::new("Power Mode", true);
        let _ = power_submenu.append_items(&[&eco_item, &balanced_item, &smooth_item]);

        let quit_item = MenuItem::with_id("quit", "Quit", true, None);

        let menu = Menu::new();
        if let Err(err) = menu.append_items(&[
            &open_item,
            &PredefinedMenuItem::separator(),
            &next_item,
            &pause_item,
            &power_submenu,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ]) {
            log::warn!("failed to populate tray menu: {err}");
            return None;
        }

        let menu_tx = tx.clone();
        let menu_ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let act = match event.id().0.as_str() {
                "open_studio" => Some(TrayAction::OpenStudio),
                "next_wallpaper" => Some(TrayAction::NextWallpaper),
                "toggle_pause" => Some(TrayAction::TogglePause),
                "power_eco" => Some(TrayAction::SetPowerMode(PerformanceMode::Eco)),
                "power_balanced" => Some(TrayAction::SetPowerMode(PerformanceMode::Balanced)),
                "power_smooth" => Some(TrayAction::SetPowerMode(PerformanceMode::Smooth)),
                "quit" => Some(TrayAction::Quit),
                _ => None,
            };
            if let Some(a) = act {
                let _ = menu_tx.send(a);
                menu_ctx.request_repaint();
            }
        })));

        let click_tx = tx;
        let click_ctx = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            let restore = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if restore {
                let _ = click_tx.send(TrayAction::OpenStudio);
                click_ctx.request_repaint();
            }
        }));

        let builder = TrayIconBuilder::new()
            .with_tooltip("ASCII Wall Studio")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(icon);

        match builder.build() {
            Ok(tray) => Some(Self {
                _tray: tray,
                pause_item,
                eco_item,
                balanced_item,
                smooth_item,
            }),
            Err(err) => {
                log::warn!("system tray unavailable (continuing without tray): {err}");
                None
            }
        }
    }

    pub fn sync_state(&self, paused: bool, mode: PerformanceMode) {
        self.pause_item.set_checked(paused);
        self.pause_item.set_text(if paused {
            "Resume Wallpaper"
        } else {
            "Pause Wallpaper"
        });
        self.eco_item.set_checked(mode == PerformanceMode::Eco);
        self.balanced_item
            .set_checked(mode == PerformanceMode::Balanced);
        self.smooth_item.set_checked(mode == PerformanceMode::Smooth);
    }
}

/// Loads `assets/mage-penguin.png` if present (downscaled cleanly), or falls back to an
/// embedded flat-vector charcoal / slate-blue / ochre wizard-penguin mascot RGBA image.
pub fn load_mascot_icon_rgba(target_size: u32) -> (Vec<u8>, u32, u32) {
    if let Some(path) = find_mage_penguin_asset() {
        if let Ok(img) = image::open(&path) {
            let resized = img.resize_exact(target_size, target_size, FilterType::Lanczos3);
            let rgba = resized.to_rgba8();
            return (rgba.into_raw(), target_size, target_size);
        }
    }

    let full = render_wizard_penguin_64();
    if target_size == 64 {
        return (full.into_raw(), 64, 64);
    }
    let resized = image::imageops::resize(&full, target_size, target_size, FilterType::Lanczos3);
    (resized.into_raw(), target_size, target_size)
}

fn find_mage_penguin_asset() -> Option<PathBuf> {
    let rel = PathBuf::from("assets/mage-penguin.png");
    if rel.is_file() {
        return Some(rel);
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors() {
            let cand = anc.join("assets/mage-penguin.png");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors() {
            let cand = anc.join("assets/mage-penguin.png");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Renders a crisp 64x64 flat-vector charcoal, slate-blue, and ochre wizard-penguin mascot.
fn render_wizard_penguin_64() -> image::RgbaImage {
    const CHARCOAL: [f32; 3] = [28.0, 32.0, 42.0];
    const CHARCOAL_DARK: [f32; 3] = [18.0, 21.0, 29.0];
    const BELLY: [f32; 3] = [238.0, 241.0, 246.0];
    const SLATE_BLUE: [f32; 3] = [71.0, 106.0, 138.0];
    const SLATE_LIGHT: [f32; 3] = [96.0, 138.0, 175.0];
    const OCHRE: [f32; 3] = [221.0, 158.0, 44.0];
    const WHITE: [f32; 3] = [248.0, 250.0, 252.0];

    image::ImageBuffer::from_fn(64, 64, |px, py| {
        let x = px as f32 + 0.5;
        let y = py as f32 + 0.5;
        let mut col = [0.0_f32; 3];
        let mut alpha = 0.0_f32;

        let blend = |dst: &mut [f32; 3], dst_a: &mut f32, src: [f32; 3], cov: f32| {
            let c = cov.clamp(0.0, 1.0);
            if c <= 0.0 {
                return;
            }
            dst[0] = dst[0] * (1.0 - c) + src[0] * c;
            dst[1] = dst[1] * (1.0 - c) + src[1] * c;
            dst[2] = dst[2] * (1.0 - c) + src[2] * c;
            *dst_a = (*dst_a + c * (1.0 - *dst_a)).clamp(0.0, 1.0);
        };

        // Feet (ochre) at bottom.
        let left_foot = ellipse_cov(x, y, 24.0, 57.5, 6.0, 3.0);
        let right_foot = ellipse_cov(x, y, 40.0, 57.5, 6.0, 3.0);
        blend(&mut col, &mut alpha, OCHRE, left_foot.max(right_foot));

        // Charcoal penguin torso + flippers + head.
        let torso = ellipse_cov(x, y, 32.0, 43.0, 16.5, 16.0);
        let head = ellipse_cov(x, y, 32.0, 27.5, 13.0, 11.5);
        let l_wing = rotated_ellipse_cov(x, y, 16.0, 43.0, 4.2, 10.5, 0.32);
        let r_wing = rotated_ellipse_cov(x, y, 48.0, 43.0, 4.2, 10.5, -0.32);
        blend(&mut col, &mut alpha, CHARCOAL_DARK, l_wing.max(r_wing));
        blend(&mut col, &mut alpha, CHARCOAL, torso.max(head));

        // Slate-blue wizard cloak collar around shoulders.
        let cloak = ellipse_cov(x, y, 32.0, 37.5, 15.0, 5.2);
        blend(&mut col, &mut alpha, SLATE_BLUE, cloak);

        // Off-white penguin belly.
        let belly = ellipse_cov(x, y, 32.0, 45.5, 10.8, 12.2);
        blend(&mut col, &mut alpha, BELLY, belly);

        // Face mask cheeks & eyes.
        let l_cheek = ellipse_cov(x, y, 27.0, 27.5, 4.2, 4.5);
        let r_cheek = ellipse_cov(x, y, 37.0, 27.5, 4.2, 4.5);
        blend(&mut col, &mut alpha, WHITE, l_cheek.max(r_cheek));

        let l_pupil = ellipse_cov(x, y, 27.6, 27.6, 1.9, 2.1);
        let r_pupil = ellipse_cov(x, y, 36.4, 27.6, 1.9, 2.1);
        blend(&mut col, &mut alpha, CHARCOAL_DARK, l_pupil.max(r_pupil));

        // Ochre beak (clean flat triangle).
        let beak = triangle_cov(x, y, (28.5, 29.8), (35.5, 29.8), (32.0, 34.4));
        blend(&mut col, &mut alpha, OCHRE, beak);

        // Pointed wizard hat cone (slightly tilted right for character) + brim + ochre band.
        let cone = triangle_cov(x, y, (19.0, 21.5), (45.0, 21.5), (36.0, 3.5));
        let tip = triangle_cov(x, y, (32.0, 8.0), (36.0, 3.5), (42.5, 7.0));
        blend(&mut col, &mut alpha, SLATE_BLUE, cone.max(tip));

        // Subtle lighter left-side fold on wizard cone.
        let cone_hi = triangle_cov(x, y, (21.5, 20.5), (31.5, 20.5), (35.5, 4.5));
        blend(&mut col, &mut alpha, SLATE_LIGHT, cone_hi * 0.55);

        // Ochre hat band just above brim.
        if (18.0..=21.2).contains(&y) {
            let t = (y - 3.5) / (21.5 - 3.5);
            let left_edge = 36.0 + (19.0 - 36.0) * t;
            let right_edge = 36.0 + (45.0 - 36.0) * t;
            let band = ((x - left_edge + 0.5).clamp(0.0, 1.0))
                .min((right_edge - x + 0.5).clamp(0.0, 1.0));
            blend(&mut col, &mut alpha, OCHRE, band);
        }

        // Wide wizard hat brim.
        let brim = rotated_ellipse_cov(x, y, 32.0, 21.5, 19.5, 3.3, -0.05);
        blend(&mut col, &mut alpha, SLATE_BLUE, brim);

        // Tiny ochre star emblem on hat front.
        let star = ellipse_cov(x, y, 32.0, 13.5, 2.0, 2.0);
        blend(&mut col, &mut alpha, OCHRE, star);

        image::Rgba([
            col[0].round().clamp(0.0, 255.0) as u8,
            col[1].round().clamp(0.0, 255.0) as u8,
            col[2].round().clamp(0.0, 255.0) as u8,
            (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
        ])
    })
}

fn ellipse_cov(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let dx = (x - cx) / rx;
    let dy = (y - cy) / ry;
    let d = (dx * dx + dy * dy).sqrt();
    let aa = 1.2 / rx.min(ry);
    (1.0 - smoothstep(1.0 - aa, 1.0 + aa, d)).clamp(0.0, 1.0)
}

fn rotated_ellipse_cov(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32, ang: f32) -> f32 {
    let dx = x - cx;
    let dy = y - cy;
    let c = ang.cos();
    let s = ang.sin();
    let ux = (dx * c + dy * s) / rx;
    let uy = (-dx * s + dy * c) / ry;
    let d = (ux * ux + uy * uy).sqrt();
    let aa = 1.2 / rx.min(ry);
    (1.0 - smoothstep(1.0 - aa, 1.0 + aa, d)).clamp(0.0, 1.0)
}

fn triangle_cov(x: f32, y: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    let edge = |p0: (f32, f32), p1: (f32, f32)| -> f32 {
        let vx = p1.0 - p0.0;
        let vy = p1.1 - p0.1;
        let len = (vx * vx + vy * vy).sqrt().max(1e-4);
        ((x - p0.0) * vy - (y - p0.1) * vx) / len
    };
    let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
    let sign = if area >= 0.0 { -1.0 } else { 1.0 };
    let d0 = edge(a, b) * sign;
    let d1 = edge(b, c) * sign;
    let d2 = edge(c, a) * sign;
    let min_d = d0.min(d1).min(d2);
    smoothstep(-0.7, 0.7, min_d)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
