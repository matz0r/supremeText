//! Look of the app: light and dark colors after Sublime Text's Monokai, the
//! system's UI font, and the SVG toolbar icons (the style of iksplorer's).

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Rect, Stroke, Theme, Ui,
    Vec2, vec2,
};
use std::sync::Arc;

// Toolbar icons: white line drawings, tinted when painted.
pub const NEW: egui::ImageSource = egui::include_image!("../assets/icons/new.svg");
pub const OPEN: egui::ImageSource = egui::include_image!("../assets/icons/open.svg");
pub const SAVE: egui::ImageSource = egui::include_image!("../assets/icons/save.svg");
pub const MINIMAP: egui::ImageSource = egui::include_image!("../assets/icons/minimap.svg");
pub const NUMBERS: egui::ImageSource = egui::include_image!("../assets/icons/line-numbers.svg");
pub const WRAP: egui::ImageSource = egui::include_image!("../assets/icons/wrap.svg");
pub const SEARCH: egui::ImageSource = egui::include_image!("../assets/icons/search.svg");
pub const PREVIEW: egui::ImageSource = egui::include_image!("../assets/icons/preview.svg");
pub const MARKS: egui::ImageSource = egui::include_image!("../assets/icons/marks.svg");
pub const EDIT: egui::ImageSource = egui::include_image!("../assets/icons/edit.svg");
pub const BOLD: egui::ImageSource = egui::include_image!("../assets/icons/bold.svg");
pub const ITALIC: egui::ImageSource = egui::include_image!("../assets/icons/italic.svg");
pub const STRIKE: egui::ImageSource = egui::include_image!("../assets/icons/strike.svg");
/// The app's icon, in its own colors
pub const LOGO: egui::ImageSource = egui::include_image!("../assets/icon.svg");
pub const HEADING: egui::ImageSource = egui::include_image!("../assets/icons/heading.svg");
pub const CODE: egui::ImageSource = egui::include_image!("../assets/icons/code.svg");
pub const LINK: egui::ImageSource = egui::include_image!("../assets/icons/link.svg");
pub const LIST: egui::ImageSource = egui::include_image!("../assets/icons/list.svg");
pub const TASK: egui::ImageSource = egui::include_image!("../assets/icons/task.svg");
pub const QUOTE: egui::ImageSource = egui::include_image!("../assets/icons/quote.svg");
pub const TABLE: egui::ImageSource = egui::include_image!("../assets/icons/table.svg");
pub const SETTINGS: egui::ImageSource = egui::include_image!("../assets/icons/settings.svg");
pub const INSTALL: egui::ImageSource = egui::include_image!("../assets/icons/install.svg");
pub const UPDATE: egui::ImageSource = egui::include_image!("../assets/icons/update.svg");
const THEME_SYSTEM: egui::ImageSource = egui::include_image!("../assets/icons/theme-system.svg");
const THEME_DARK: egui::ImageSource = egui::include_image!("../assets/icons/theme-dark.svg");
const THEME_LIGHT: egui::ImageSource = egui::include_image!("../assets/icons/theme-light.svg");

pub const ICON_BUTTON: Vec2 = vec2(30., 26.);
const ICON: f32 = 16.;

pub fn setup(ctx: &egui::Context) {
    egui_extras::install_image_loaders(ctx);
    ctx.set_fonts(fonts());
    ctx.all_styles_mut(|style| {
        use egui::{FontId, TextStyle};
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.));
        // Only used for window titles: kept small, for a slim title bar.
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(16.));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(14.));
        let spacing = &mut style.spacing;
        spacing.item_spacing = vec2(6., 6.);
        spacing.button_padding = vec2(10., 4.);
        spacing.interact_size.y = 28.;
        // The title bar is the title plus this margin above and below it.
        spacing.window_margin = egui::Margin::symmetric(16, 10);
        spacing.menu_margin = egui::Margin::same(10);
    });
    ctx.style_mut_of(Theme::Dark, |style| dark(&mut style.visuals));
    ctx.style_mut_of(Theme::Light, |style| light(&mut style.visuals));
}

/// Marks the pane in use, unsaved texts and the drop position.
pub fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(0xff, 0x9d, 0x3b)
    } else {
        Color32::from_rgb(0xc2, 0x5a, 0x00)
    }
}

/// The green of what is switched on or shown: toolbar buttons and the files in
/// the lists. Selected text keeps the theme's own selection color.
pub struct Active {
    pub fill: Color32,
    pub icon: Color32,
    pub text: Color32,
}

pub fn active(ui: &Ui) -> Active {
    if ui.visuals().dark_mode {
        Active {
            fill: Color32::from_rgb(0x2f, 0x4a, 0x39),
            icon: Color32::from_rgb(0x86, 0xd9, 0x9b),
            text: Color32::WHITE,
        }
    } else {
        Active {
            fill: Color32::from_rgb(0xcb, 0xe3, 0xd3),
            icon: Color32::from_rgb(0x2b, 0x75, 0x3e),
            text: Color32::from_rgb(0x14, 0x30, 0x1d),
        }
    }
}

/// Links in the Markdown preview
pub fn link(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(0x66, 0xd9, 0xef)
    } else {
        Color32::from_rgb(0x0b, 0x62, 0xb8)
    }
}

/// Colors of both themes, apart from their base colors.
struct Palette {
    panel: Color32,
    window: Color32,
    field: Color32,
    stripe: Color32,
    border: Color32,
    text: Color32,
    weak: Color32,
    strong: Color32,
    button: Color32,
    hovered: Color32,
    pressed: Color32,
    selection: Color32,
    selected_text: Color32,
}

fn apply(v: &mut egui::Visuals, p: Palette) {
    v.panel_fill = p.panel;
    v.window_fill = p.window;
    v.window_stroke = Stroke::new(1., p.border);
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.stripe;
    v.weak_text_color = Some(p.weak);
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1., p.selected_text);
    v.text_cursor.stroke.color = p.strong;
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1., p.border);
    w.noninteractive.fg_stroke = Stroke::new(1., p.text);
    for (state, fill) in [
        (&mut w.inactive, p.button),
        (&mut w.hovered, p.hovered),
        (&mut w.active, p.pressed),
        (&mut w.open, p.hovered),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.5, p.text);
        state.corner_radius = CornerRadius::same(6);
        state.expansion = 0.;
    }
    w.hovered.fg_stroke.color = p.strong;
    w.active.fg_stroke.color = p.strong;
    w.noninteractive.corner_radius = CornerRadius::same(6);
}

fn dark(v: &mut egui::Visuals) {
    apply(
        v,
        Palette {
            panel: Color32::from_rgb(0x1e, 0x1f, 0x1c),
            window: Color32::from_rgb(0x2d, 0x2e, 0x28),
            field: Color32::from_rgb(0x27, 0x28, 0x22),
            stripe: Color32::from_rgb(0x33, 0x34, 0x2d),
            border: Color32::from_rgb(0x3b, 0x3c, 0x35),
            text: Color32::from_rgb(0xe6, 0xe6, 0xe0),
            weak: Color32::from_rgb(0xa3, 0xa4, 0x98),
            strong: Color32::from_rgb(0xff, 0xff, 0xff),
            button: Color32::from_rgb(0x2f, 0x30, 0x2a),
            hovered: Color32::from_rgb(0x2c, 0x3d, 0x32),
            pressed: Color32::from_rgb(0x3d, 0x5e, 0x48),
            selection: Color32::from_rgb(0x49, 0x48, 0x3e),
            selected_text: Color32::from_rgb(0xff, 0xff, 0xff),
        },
    );
    v.error_fg_color = Color32::from_rgb(0xff, 0x7b, 0x72);
    v.warn_fg_color = Color32::from_rgb(0xf0, 0xb4, 0x4c);
}

fn light(v: &mut egui::Visuals) {
    apply(
        v,
        Palette {
            panel: Color32::from_rgb(0xec, 0xec, 0xec),
            window: Color32::from_rgb(0xff, 0xff, 0xff),
            field: Color32::from_rgb(0xfa, 0xfa, 0xfa),
            stripe: Color32::from_rgb(0xf0, 0xf0, 0xf0),
            border: Color32::from_rgb(0xd2, 0xd2, 0xd0),
            text: Color32::from_rgb(0x2b, 0x2b, 0x28),
            weak: Color32::from_rgb(0x62, 0x62, 0x5c),
            strong: Color32::from_rgb(0x00, 0x00, 0x00),
            button: Color32::from_rgb(0xe2, 0xe2, 0xe1),
            hovered: Color32::from_rgb(0xd9, 0xea, 0xe0),
            pressed: Color32::from_rgb(0xb9, 0xd9, 0xc4),
            selection: Color32::from_rgb(0xcf, 0xd9, 0xe6),
            selected_text: Color32::from_rgb(0x14, 0x26, 0x3d),
        },
    );
    v.error_fg_color = Color32::from_rgb(0xc0, 0x23, 0x1e);
    v.warn_fg_color = Color32::from_rgb(0x9a, 0x5b, 0x00);
}

/// The font family for bold text in the Markdown preview
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// The desktop's sans-serif font in front of egui's thin built-in one, for
/// sharper text, and its bold version. The built-in one if there is none.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    if let Some(bytes) = system_font(false) {
        add_font(&mut fonts, FontFamily::Proportional, "system", bytes);
    }
    let regular = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(bold(), regular);
    if let Some(bytes) = system_font(true) {
        add_font(&mut fonts, bold(), "system-bold", bytes);
    }
    fonts
}

#[cfg(windows)]
fn system_font(bold: bool) -> Option<Vec<u8>> {
    let windows = std::env::var_os("WINDIR")?;
    let file = if bold { "segoeuib.ttf" } else { "segoeui.ttf" };
    std::fs::read(std::path::Path::new(&windows).join("Fonts").join(file)).ok()
}

fn add_font(fonts: &mut FontDefinitions, family: FontFamily, name: &str, bytes: Vec<u8>) {
    fonts
        .font_data
        .insert(name.into(), Arc::new(FontData::from_owned(bytes)));
    fonts
        .families
        .entry(family)
        .or_default()
        .insert(0, name.into());
}

/// The font fontconfig picks, if egui can read it.
#[cfg(not(windows))]
fn system_font(bold: bool) -> Option<Vec<u8>> {
    let style = if bold { "Bold" } else { "Regular" };
    let output = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", &format!("sans-serif:style={style}")])
        .output()
        .ok()?;
    let path = String::from_utf8(output.stdout).ok()?;
    let lower = path.to_lowercase();
    if !(lower.ends_with(".ttf") || lower.ends_with(".otf")) {
        return None;
    }
    std::fs::read(path).ok()
}

/// Draws `icon` at `size` points, centered in `rect`, in `color`.
fn paint_icon(ui: &Ui, rect: Rect, icon: egui::ImageSource, size: f32, color: Color32) {
    egui::Image::new(icon)
        .tint(color)
        .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(size)));
}

/// A toolbar button showing an SVG `icon`, in the button's text color.
pub fn icon_button(
    ui: &mut Ui,
    icon: egui::ImageSource,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new("").min_size(ICON_BUTTON));
    let color = ui.style().interact(&response).fg_stroke.color;
    let color = if enabled {
        color
    } else {
        color.gamma_multiply(ui.visuals().disabled_alpha)
    };
    paint_icon(ui, response.rect, icon, ICON, color);
    response.on_hover_text(tooltip)
}

/// An icon button without a background until it is hovered.
pub fn flat_icon_button(ui: &mut Ui, icon: egui::ImageSource, tooltip: &str) -> egui::Response {
    let response = ui.add(
        egui::Button::new("")
            .min_size(ICON_BUTTON)
            .frame_when_inactive(false),
    );
    let color = ui.style().interact(&response).fg_stroke.color;
    paint_icon(ui, response.rect, icon, ICON, color);
    response.on_hover_text(tooltip)
}

/// An icon button that stays highlighted while `on`.
pub fn toggle_button(
    ui: &mut Ui,
    icon: egui::ImageSource,
    on: bool,
    tooltip: &str,
) -> egui::Response {
    let active = active(ui);
    let response = ui
        .scope(|ui| {
            ui.visuals_mut().selection.bg_fill = active.fill;
            ui.add(egui::Button::selectable(on, "").min_size(ICON_BUTTON))
        })
        .inner;
    let color = if on {
        active.icon
    } else {
        ui.style()
            .interact_selectable(&response, false)
            .fg_stroke
            .color
    };
    paint_icon(ui, response.rect, icon, ICON, color);
    response.on_hover_text(tooltip)
}

/// An icon with a label, e.g. for menu entries.
pub fn icon_and_text(
    ui: &Ui,
    icon: egui::ImageSource<'static>,
    text: &str,
) -> egui::Button<'static> {
    let image = egui::Image::new(icon)
        .tint(ui.visuals().text_color())
        .fit_to_exact_size(Vec2::splat(16.));
    egui::Button::image_and_text(image, text.to_owned())
}

/// Follow the system theme, or pick dark or light. Laid out right to left,
/// so on screen the order is System, Dark, Light.
pub fn theme_buttons(ui: &mut Ui) {
    use egui::ThemePreference;
    let mut preference = ui.options(|o| o.theme_preference);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        for (choice, icon, tip) in [
            (ThemePreference::Light, THEME_LIGHT, "Light theme"),
            (ThemePreference::Dark, THEME_DARK, "Dark theme"),
            (
                ThemePreference::System,
                THEME_SYSTEM,
                "Follow the system theme",
            ),
        ] {
            if toggle_button(ui, icon, preference == choice, tip).clicked() {
                preference = choice;
            }
        }
    });
    ui.ctx().set_theme(preference);
}
