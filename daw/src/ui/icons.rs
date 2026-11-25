//! The editor's icons: Lucide (ISC; some derived from Feather, MIT), stored white in
//! `resources/icons/lucide` (see its README and LICENSE) and tinted where they are shown.

use eframe::egui;

/// Edge of an icon in a button or beside text, in points.
pub const SIZE: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Stop,
    ArrowUp,
    ArrowDown,
    Delete,
    NewFolder,
    Add,
    Import,
    Export,
    Rename,
    Copy,
    Close,
    Music,
    Warning,
    /// Load into memory.
    Load,
    /// Free from memory.
    Unload,
}

impl Icon {
    pub const ALL: [Icon; 16] = [
        Icon::Play,
        Icon::Stop,
        Icon::ArrowUp,
        Icon::ArrowDown,
        Icon::Delete,
        Icon::NewFolder,
        Icon::Add,
        Icon::Import,
        Icon::Export,
        Icon::Rename,
        Icon::Copy,
        Icon::Close,
        Icon::Music,
        Icon::Warning,
        Icon::Load,
        Icon::Unload,
    ];

    fn source(self) -> egui::ImageSource<'static> {
        match self {
            Icon::Play => egui::include_image!("../../../resources/icons/lucide/play.svg"),
            Icon::Stop => egui::include_image!("../../../resources/icons/lucide/square.svg"),
            Icon::ArrowUp => egui::include_image!("../../../resources/icons/lucide/arrow-up.svg"),
            Icon::ArrowDown => {
                egui::include_image!("../../../resources/icons/lucide/arrow-down.svg")
            }
            Icon::Delete => egui::include_image!("../../../resources/icons/lucide/trash-2.svg"),
            Icon::NewFolder => {
                egui::include_image!("../../../resources/icons/lucide/folder-plus.svg")
            }
            Icon::Add => egui::include_image!("../../../resources/icons/lucide/plus.svg"),
            Icon::Import => egui::include_image!("../../../resources/icons/lucide/file-input.svg"),
            Icon::Export => {
                egui::include_image!("../../../resources/icons/lucide/file-output.svg")
            }
            Icon::Rename => egui::include_image!("../../../resources/icons/lucide/pencil.svg"),
            Icon::Copy => egui::include_image!("../../../resources/icons/lucide/copy.svg"),
            Icon::Close => egui::include_image!("../../../resources/icons/lucide/x.svg"),
            Icon::Music => egui::include_image!("../../../resources/icons/lucide/music.svg"),
            Icon::Warning => {
                egui::include_image!("../../../resources/icons/lucide/triangle-alert.svg")
            }
            Icon::Load => {
                egui::include_image!("../../../resources/icons/lucide/hard-drive-download.svg")
            }
            Icon::Unload => {
                egui::include_image!("../../../resources/icons/lucide/hard-drive-upload.svg")
            }
        }
    }

    /// The icon in `color`, at the standard size.
    pub fn image(self, color: egui::Color32) -> egui::Image<'static> {
        egui::Image::new(self.source())
            .fit_to_exact_size(egui::vec2(SIZE, SIZE))
            .tint(color)
    }

    /// A button showing only the icon. `name` says what it does, for screen readers and
    /// tests (it is the button's accessible label) and as its tooltip.
    pub fn button(self, ui: &egui::Ui, name: &str) -> egui::Button<'static> {
        egui::Button::image(self.image(ui.visuals().text_color()).alt_text(name))
    }

    /// A button with the icon before `text` (the accessible label is the text).
    pub fn button_with_text(self, ui: &egui::Ui, text: &str) -> egui::Button<'static> {
        egui::Button::image_and_text(self.image(ui.visuals().text_color()), text.to_owned())
    }

    /// Paint the icon into `rect` (for custom-drawn parts such as the timeline).
    pub fn paint(self, ui: &egui::Ui, rect: egui::Rect, color: egui::Color32) {
        self.image(color).paint_at(ui, rect);
    }
}

/// Make the SVG icons loadable. Cheap to call every frame (it does nothing once done).
pub fn install(ctx: &egui::Context) {
    egui_extras::install_image_loaders(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_rasterises_sharp_at_its_drawn_size() {
        let ctx = egui::Context::default();
        install(&ctx);
        for icon in Icon::ALL {
            // Loading through the widget registers the icon's bytes.
            let loaded = icon
                .image(egui::Color32::WHITE)
                .load_for_size(&ctx, egui::vec2(SIZE, SIZE));
            assert!(loaded.is_ok(), "{icon:?} did not load");
            let egui::ImageSource::Bytes { uri, .. } = icon.source() else {
                panic!("{icon:?} is not embedded");
            };
            // Rasterised at exactly the pixels it covers (1x and 2x screens), not scaled up.
            for pixels in [14, 28] {
                let hint = egui::SizeHint::Size {
                    width: pixels,
                    height: pixels,
                    maintain_aspect_ratio: true,
                };
                match ctx.try_load_image(&uri, hint) {
                    Ok(egui::load::ImagePoll::Ready { image }) => {
                        assert_eq!(image.size, [pixels as usize; 2], "{icon:?}");
                        assert!(image.pixels.iter().any(|p| p.a() > 0), "{icon:?} is blank");
                    }
                    Ok(egui::load::ImagePoll::Pending { .. }) => panic!("{icon:?} pending"),
                    Err(e) => panic!("{icon:?} did not load: {e}"),
                }
            }
        }
    }
}
