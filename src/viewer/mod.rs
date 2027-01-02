use eframe::emath::GuiRounding;
mod worker;

use crate::render;
use eframe::egui::{self, *};
use egui_wgpu::{
    RenderState,
    wgpu::{self, util::DeviceExt},
};
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, SyncSender, TryRecvError},
};
use worker::{Key as PageKey, Reply, Request};

pub fn run(path: Option<PathBuf>) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([900., 850.])
            .with_min_inner_size([590., 320.]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "Blink",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
            let (send, receive) = worker::start(cc.egui_ctx.clone());
            let mut viewer = Viewer {
                send,
                receive,
                busy: false,
                pending: None,
                id: 0,
                error: None,
                ratios: vec![],
                textures: vec![],
                failures: vec![],
                candidate: None,
                current: 0,
                jump: None,
                offset: 0.,
                zoom: Zoom::Width(1.),
                viewport: Vec2::ZERO,
                pages: vec![],
            };
            if let Some(path) = path {
                viewer.open(&cc.egui_ctx, path);
            }
            Ok(Box::new(viewer))
        }),
    )
    .map_err(|e| e.to_string())
}

#[derive(Clone, Copy, PartialEq)]
enum Zoom {
    Width(f32),
    Page,
}

struct Viewer {
    send: SyncSender<Request>,
    receive: Receiver<Reply>,
    busy: bool,
    pending: Option<PathBuf>,
    id: u64,
    error: Option<String>,
    ratios: Vec<f32>,
    textures: Vec<Texture>,
    failures: Vec<(PageKey, String)>,
    candidate: Option<PageKey>,
    current: usize,
    jump: Option<usize>,
    offset: f32,
    zoom: Zoom,
    viewport: Vec2,
    pages: Vec<Rect>,
}

fn upload(gpu: &RenderState, frame: &render::Frame) -> TextureId {
    let texture = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some("PDF page"),
            size: wgpu::Extent3d {
                width: frame.width,
                height: frame.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &frame.pixels,
    );
    gpu.renderer.write().register_native_texture(
        &gpu.device,
        &texture.create_view(&Default::default()),
        wgpu::FilterMode::Linear,
    )
}

// Reserve room for previous resolutions and previews during replacement.
const RETAINED_PIXELS: usize = 32 * 1024 * 1024;

struct Texture {
    key: PageKey,
    id: TextureId,
    pixels: usize,
}

fn preview_width(ratio: f32, limit: i32) -> i32 {
    1200_f32
        .min(limit as f32 / ratio)
        .min((1_500_000. / ratio).sqrt())
        .floor()
        .max(1.) as i32
}

impl PageKey {
    fn can_display(self, old: Self) -> bool {
        self == old || (old.region.is_none() && self.same_page(old))
    }

    fn same_page(self, other: Self) -> bool {
        self.document == other.document && self.index == other.index
    }
}

// Use the whole page when it fits. Otherwise rasterize just the visible
// rectangle with PDFium's origin offset, at the same physical pixel scale.
fn target(
    document: u64,
    index: usize,
    rect: Rect,
    clip: Rect,
    scale: f32,
    limit: i32,
    count: usize,
) -> PageKey {
    let size = rect.size() * scale;
    let mut key = PageKey {
        document,
        index,
        width: size.x.round() as i32,
        region: None,
    };
    let budget = (16_000_000 / count).min(8_000_000) as f32;
    if size.max_elem() <= limit as f32 && size.x * size.y <= budget {
        return key;
    }
    let area = rect.intersect(clip);
    let extent = area.size() * scale;
    // Leave room for both edges rounding to the nearest pixel when downsampling.
    let shrink = if extent.x * extent.y <= budget && extent.max_elem() <= limit as f32 {
        1.
    } else {
        (budget / ((extent.x + 2.) * (extent.y + 2.)))
            .sqrt()
            .min((limit - 1) as f32 / extent.max_elem())
    }
    .min(65535. / size.max_elem());
    key.width = if shrink == 1. {
        key.width
    } else {
        (size.x * shrink).floor().max(1.) as i32
    };
    let s = key.width as f32 / rect.width();
    let start = (area.min - rect.min) * s;
    let end = (area.max - rect.min) * s;
    let x = (start.x.round() as i32).min(key.width - 1);
    let height = (rect.height() * s).round().max(1.) as i32;
    let y = (start.y.round() as i32).min(height - 1);
    key.region = Some(render::Region {
        x,
        y,
        width: (end.x.round() as i32 - x).max(1),
        height: (end.y.round() as i32 - y).max(1),
    });
    key
}

fn at_top(page: Rect, top: f32) -> bool {
    page.bottom() > top + 16.
}

impl Viewer {
    fn open(&mut self, ctx: &Context, path: PathBuf) {
        self.id += 1;
        self.error = None;
        self.current = 0;
        self.jump = Some(0);
        self.offset = 0.;
        self.candidate = None;
        self.failures.clear();
        self.ratios.clear();
        self.pages.clear();
        self.zoom = Zoom::Width(1.);
        ctx.send_viewport_cmd(ViewportCommand::Title(format!(
            "{} — Blink",
            path.file_name().unwrap_or_default().to_string_lossy()
        )));
        self.pending = Some(path);
    }

    fn go(&mut self, index: usize) {
        if self.ratios.is_empty() {
            return;
        }
        self.current = index.min(self.ratios.len() - 1);
        self.jump = Some(self.current);
        self.offset = 0.;
    }

    fn set_zoom(&mut self, zoom: Zoom) {
        if self.zoom != zoom {
            self.zoom = zoom;
            self.pages.clear();
            if zoom == Zoom::Page {
                self.offset = 0.;
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let shortcut = |key| ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, key));
        if shortcut(Key::W) || shortcut(Key::Q) {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        let open = shortcut(Key::O);
        let plus = shortcut(Key::Plus) || shortcut(Key::Equals);
        let minus = shortcut(Key::Minus);
        let width = shortcut(Key::Num1);
        let fit = shortcut(Key::Num0);
        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(path) = dropped {
            self.open(ui.ctx(), path);
        }
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            if (ui.button("Open…").clicked() || open)
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
            {
                self.open(ui.ctx(), path);
            }
            if self.ratios.is_empty() {
                return;
            }
            ui.separator();
            let last = self.ratios.len() - 1;
            if ui
                .add_enabled(self.current > 0, Button::new("Prev"))
                .clicked()
                || ui.input(|i| i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp))
            {
                self.go(self.current.saturating_sub(1));
            }
            ui.label(format!("{} / {}", self.current + 1, last + 1));
            if ui
                .add_enabled(self.current < last, Button::new("Next"))
                .clicked()
                || ui.input(|i| i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::PageDown))
            {
                self.go(self.current + 1);
            }
            if ui.input(|i| i.key_pressed(Key::Home)) {
                self.go(0);
            }
            if ui.input(|i| i.key_pressed(Key::End)) {
                self.go(last);
            }
            ui.separator();
            let factor = match self.zoom {
                Zoom::Width(z) => z,
                Zoom::Page => self
                    .pages
                    .get(self.current)
                    .map_or(1., |p| p.width() / (self.viewport.x - 32.).max(1.)),
            };
            let mut change = ui.input(|i| i.zoom_delta());
            if ui.button("−").clicked() || minus {
                change = 1. / 1.2;
            }
            ui.label(format!("{:.0}%", 100. * factor))
                .on_hover_text("Relative to fit width");
            if ui.button("+").clicked() || plus {
                change = 1.2;
            }
            if change != 1. {
                self.set_zoom(Zoom::Width((factor * change).clamp(0.2, 5.)));
            }
            if ui
                .selectable_label(self.zoom == Zoom::Width(1.), "Fit width")
                .clicked()
                || width
            {
                self.set_zoom(Zoom::Width(1.));
            }
            if ui
                .selectable_label(self.zoom == Zoom::Page, "Fit page")
                .clicked()
                || fit
            {
                self.set_zoom(Zoom::Page);
            }
        });
    }

    fn layout(&mut self, size: Vec2) {
        if self.viewport == size && !self.pages.is_empty() {
            return;
        }
        self.viewport = size;
        self.pages.clear();
        let width = (size.x - 32.).max(1.);
        let height = (size.y - 32.).max(1.);
        let mut top = 16.;
        for &ratio in &self.ratios {
            let w = match self.zoom {
                Zoom::Page => width.min(height / ratio),
                Zoom::Width(z) => width * z,
            };
            let page =
                Rect::from_min_size(pos2(((size.x - w) * 0.5).max(16.), top), vec2(w, w * ratio));
            self.pages.push(page);
            // Even exceptionally wide pages have a bounded number of visible slots.
            top += (page.height() + 16.).max(size.y / 8.);
        }
        self.jump = Some(self.current);
    }

    fn request(&mut self, request: Request) {
        if self.send.try_send(request).is_ok() {
            self.busy = true;
        } else {
            self.error = Some("Rendering worker unavailable".into());
        }
    }

    fn update_textures(
        &mut self,
        ui: &Ui,
        gpu: &RenderState,
        visible: &[(PageKey, Rect)],
        reply: Option<Reply>,
        limit: i32,
    ) {
        let clip = ui.clip_rect();
        let mut wanted = Vec::new();
        for &(key, rect) in visible {
            if self.textures.iter().any(|t| t.key == key) {
                continue;
            }
            let has_base = self
                .textures
                .iter()
                .any(|t| t.key.same_page(key) && t.key.region.is_none());
            let mut next = key;
            if !has_base && key.region.is_some() {
                next.region = None;
                next.width = preview_width(self.ratios[key.index], limit).min(key.width);
            }
            wanted.push((next, has_base, rect.intersect(clip).area()));
        }
        self.failures
            .retain(|(key, _)| wanted.iter().any(|(k, _, _)| k == key));
        if let Some(Reply::Page(key, result)) = reply
            && wanted.iter().any(|(k, _, _)| *k == key)
        {
            match result {
                Ok(frame) => {
                    let id = upload(gpu, &frame);
                    self.textures.retain(|texture| {
                        let old = texture.key;
                        let replace =
                            old.same_page(key) && (key.region.is_none() || old.region.is_some());
                        if replace {
                            gpu.renderer.write().free_texture(&texture.id);
                        }
                        !replace
                    });
                    self.textures.push(Texture {
                        key,
                        id,
                        pixels: frame.pixels.len() / 4,
                    });
                    if key.region.is_none()
                        && visible
                            .iter()
                            .any(|(k, _)| k.same_page(key) && k.region.is_some())
                    {
                        // This preview needs a follow-up crop.
                        ui.ctx().request_repaint();
                    }
                }
                Err(error) => self.failures.push((key, error)),
            }
            wanted.retain(|(k, _, _)| *k != key);
        }

        // The current targets share 16 MP. If several large previews survive
        // a layout change, shed obsolete crops first, then oversized previews.
        while self.textures.iter().map(|t| t.pixels).sum::<usize>() > RETAINED_PIXELS {
            let (index, _) = self
                .textures
                .iter()
                .enumerate()
                .filter(|(_, t)| !visible.iter().any(|(k, _)| *k == t.key))
                .max_by_key(|(_, t)| (t.key.region.is_some(), t.pixels))
                .expect("current targets alone fit the texture budget");
            gpu.renderer
                .write()
                .free_texture(&self.textures.remove(index).id);
            ui.ctx().request_repaint();
        }

        // Recompute the single best request rather than queueing scroll history.
        let best = wanted
            .into_iter()
            .filter(|(k, _, _)| !self.failures.iter().any(|(failed, _)| failed == k))
            .max_by(|a, b| b.1.cmp(&a.1).then(a.2.total_cmp(&b.2)));
        if let Some((key, refining, _)) = best {
            // Coalesce changing refinements across UI passes without a timer.
            let stable = self.candidate.replace(key) == Some(key);
            if !self.busy {
                if refining && !stable {
                    ui.ctx().request_repaint();
                } else {
                    self.request(Request::Page(key));
                }
            }
        } else {
            self.candidate = None;
        }
    }

    fn paint(&mut self, ui: &mut Ui, gpu: &RenderState, view: Rect, reply: Option<Reply>) {
        let first = self.pages.partition_point(|p| p.bottom() <= view.top());
        let end = self.pages.partition_point(|p| p.top() < view.bottom());
        let scale = ui.ctx().pixels_per_point();
        let origin = ui.min_rect().min.to_vec2();
        let clip = ui.clip_rect();
        let limit = gpu.device.limits().max_texture_dimension_2d.min(8192) as i32;
        let mut visible = Vec::new();
        for index in first..end {
            let p = self.pages[index].translate(origin);
            let width = (p.width() * scale).round().max(1.);
            let height = (width * self.ratios[index]).round().max(1.);
            let rect =
                Rect::from_min_size(p.min.round_to_pixels(scale), vec2(width, height) / scale);
            if !rect.intersect(clip).is_positive() {
                continue;
            }
            let key = target(self.id, index, rect, clip, scale, limit, end - first);
            visible.push((key, rect));
        }

        self.textures.retain(|texture| {
            let keep = visible.iter().any(|(key, _)| key.can_display(texture.key));
            if !keep {
                gpu.renderer.write().free_texture(&texture.id);
            }
            keep
        });
        if let Some((key, _)) = visible
            .iter()
            .find(|(k, _)| at_top(self.pages[k.index], view.top()))
            .or(visible.first())
        {
            if self.current != key.index {
                ui.ctx().request_repaint();
            }
            self.current = key.index;
            let p = self.pages[self.current];
            self.offset = ((view.top() + 16. - p.top()) / p.height()).clamp(0., 1.);
        }

        self.update_textures(ui, gpu, &visible, reply, limit);

        for (key, rect) in visible {
            // Draw one image. A rescaled partial crop creates a moving seam.
            let image = self
                .textures
                .iter()
                .find(|t| t.key == key)
                .or_else(|| self.textures.iter().find(|t| key.can_display(t.key)));
            if let Some(texture) = image {
                let dest = if texture.key.region.is_some() {
                    rect.intersect(clip).round_to_pixels(scale)
                } else {
                    rect
                };
                ui.painter().with_clip_rect(rect).image(
                    texture.id,
                    dest,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            } else {
                ui.painter().rect_filled(rect, 0., Color32::WHITE);
            }
            if let Some((_, error)) = self.failures.iter().find(|(k, _)| k.same_page(key)) {
                let area = rect.intersect(clip);
                ui.painter().rect_filled(
                    Rect::from_center_size(area.center(), vec2(area.width(), 32.)),
                    0.,
                    Color32::WHITE,
                );
                ui.painter().text(
                    area.center(),
                    Align2::CENTER_CENTER,
                    error,
                    FontId::proportional(14.),
                    Color32::DARK_RED,
                );
            }
        }
    }
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let gpu = frame.wgpu_render_state().expect("wgpu renderer");
        Panel::top("tools")
            .exact_size(40.)
            .resizable(false)
            .show(ui, |ui| self.toolbar(ui));
        let mut page = None;
        match self.receive.try_recv() {
            Ok(msg) => {
                self.busy = false;
                match msg {
                    Reply::Open(id, result) if id == self.id => match result {
                        Ok(ratios) => self.ratios = ratios,
                        Err(e) => {
                            eprintln!("{e}");
                            self.error = Some("Could not open this PDF. Check that the file exists, is valid and does not require a password.".into());
                        }
                    },
                    Reply::Fatal(e) => {
                        eprintln!("{e}");
                        self.error = Some(
                            "PDFium unavailable. Run sh scripts/setup-pdfium.sh and restart Blink."
                                .into(),
                        );
                        self.pending = None;
                    }
                    Reply::Page(..) => page = Some(msg),
                    _ => {}
                }
            }
            Err(TryRecvError::Disconnected) => {
                self.busy = false;
                self.pending = None;
                self.error
                    .get_or_insert_with(|| "Rendering worker stopped. Restart Blink.".into());
            }
            Err(TryRecvError::Empty) => {}
        }
        if !self.busy
            && let Some(path) = self.pending.take()
        {
            self.request(Request::Open(self.id, path));
        }
        CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ui.visuals().extreme_bg_color))
            .show(ui, |ui| {
                if self.ratios.is_empty() || self.error.is_some() {
                    for texture in self.textures.drain(..) {
                        gpu.renderer.write().free_texture(&texture.id);
                    }
                    ui.centered_and_justified(|ui| {
                        if let Some(e) = &self.error {
                            ui.label(e);
                        } else if self.busy {
                            ui.label("Opening PDF…");
                        } else {
                            ui.label("Drop a PDF here or press Cmd+O to open");
                        }
                    });
                    return;
                }
                let size = ui.available_size();
                self.layout(size);
                // Don't spring back toward the old document extent after zooming.
                ui.spacing_mut().scroll.kinetic.rubber_band = false;
                ui.spacing_mut().scroll.fade.strength = 0.;
                let mut scroll = ScrollArea::both()
                    .id_salt(self.id)
                    .auto_shrink(false)
                    .content_margin(0);
                if let Some(index) = self.jump.take() {
                    let rect = self.pages[index];
                    scroll = scroll.scroll_offset(vec2(
                        (rect.center().x - size.x / 2.).max(0.),
                        rect.top() - 16. + self.offset * rect.height(),
                    ));
                }
                scroll.show_viewport(ui, |ui, view| {
                    let last = self.pages.last().unwrap();
                    // Let the last page reach the top even when it is shorter than the window.
                    let bottom = (last.bottom() + 16.).max(last.top() - 16. + size.y);
                    ui.set_min_size(vec2(self.pages[0].right() + 16., bottom));
                    self.paint(ui, gpu, view, page);
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_and_memory_limits() {
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(900., 720.));
        let page = Rect::from_min_size(pos2(16., 16.), vec2(868., 1157.5));
        let normal = target(1, 0, page, clip, 2., 8192, 1);
        assert_eq!(normal.width, 1736);
        assert!(normal.region.is_none());
        for zoom in [2., 4., 5.] {
            let page = Rect::from_min_size(pos2(-250., -125.), vec2(868., 1157.5) * zoom);
            let detail = target(1, 0, page, clip, 2., 8192, 1);
            assert_eq!(detail.width, (1736. * zoom) as i32);
            assert_eq!(
                detail.region,
                Some(render::Region {
                    x: 500,
                    y: 250,
                    width: 1800,
                    height: 1440
                })
            );
        }
        for count in 1..=10 {
            for ratio in [0.001, 0.5, 1., 1.33333, 2., 1000.] {
                let w = preview_width(ratio, 8192);
                assert!(w as f32 * ratio <= 8192.);
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(5200., 5200. * ratio));
                let key = target(1, 0, rect, rect, 2., 8192, count);
                let r = key.region.unwrap();
                assert!(r.width <= 8192 && r.height <= 8192);
                assert!(r.width * r.height <= 8_000_000);
                assert!(count * (r.width * r.height) as usize <= 16 * 1024 * 1024);
            }
        }
    }

    #[test]
    fn scrolling_only_changes_the_region_at_high_zoom() {
        let view = Rect::from_min_size(Pos2::ZERO, vec2(900., 720.));
        for zoom in [1., 4.] {
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(900., 1200.) * zoom);
            let first = target(1, 0, rect, view, 2., 8192, 1);
            let moved = target(1, 0, rect.translate(vec2(0., -180.)), view, 2., 8192, 1);
            assert!(first.same_page(moved));
            assert_eq!(first == moved, zoom == 1.);
            assert_eq!(
                moved.region.map(|r| r.y),
                if zoom == 1. { None } else { Some(360) }
            );
        }
    }

    #[test]
    fn jump_keeps_short_pages_current() {
        let page = Rect::from_min_size(pos2(0., 116.), vec2(900., 2.));
        assert!(at_top(page, 100.));
        assert!(!at_top(page, 118.));
    }

    #[test]
    fn only_full_previews_survive_view_changes() {
        let crop = render::Region {
            x: 10,
            y: 20,
            width: 900,
            height: 720,
        };
        let key = PageKey {
            document: 2,
            index: 3,
            width: 6000,
            region: Some(crop),
        };
        let base = PageKey {
            width: 1200,
            region: None,
            ..key
        };
        assert!(key.can_display(base));
        assert!(key.can_display(key));
        assert!(!key.can_display(PageKey {
            document: 1,
            ..base
        }));
        assert!(!key.can_display(PageKey { index: 4, ..base }));
        assert!(!key.can_display(PageKey { width: 3000, ..key }));
        assert!(!key.can_display(PageKey {
            region: Some(render::Region { y: 21, ..crop }),
            ..key
        }));
        assert!(!base.can_display(key));
    }
}
