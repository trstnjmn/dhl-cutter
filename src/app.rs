//! The egui/eframe desktop frontend.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use anyhow::Context;
use egui::{ColorImage, Panel, TextureHandle, TextureOptions};
use image::RgbaImage;
use rfd::FileDialog;

use crate::core::config::{Config, Theme};
use crate::core::detect::detect_crop;
use crate::core::document::{export_stem, load_file};
use crate::core::layout::{
    LABEL_HEIGHT_MM, LABEL_WIDTH_MM, compose_label, output_pixels, save_png,
};
use crate::core::printing::{self, Printer};
use crate::core::rotation::{RotationAnalysis, analyze_rotation};
use crate::core::types::{
    CropMethod, CropResult, Rect, Rotation, SourceKind, SourcePage, words_in_rect,
};
use crate::core::update::{self, ReleaseInfo};

enum WorkerEvent {
    Loaded {
        pages: Vec<SourcePage>,
        failures: Vec<String>,
    },
    Printers(Vec<Printer>),
    PickedFiles(Vec<PathBuf>),
    PickedSave(PathBuf),
    Exported(PathBuf),
    ExportFailed(String),
    Printed,
    PrintFailed(String),
    UpdateChecked(Result<Option<ReleaseInfo>, String>),
    UpdateDownloaded(Result<PathBuf, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreviewMode {
    /// Rendered source page with an adjustable crop rectangle.
    Original,
    /// Final 100 x 150 mm label.
    Result,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CropHandle {
    Move,
    Nw,
    Ne,
    Sw,
    Se,
}

/// Crop rectangle constrained to the 100 x 150 mm aspect ratio, or free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CropRectMode {
    AspectLocked,
    Free,
}

fn adjust_crop(rect: Rect, dx: f32, dy: f32, handle: CropHandle, bounds: (u32, u32)) -> Rect {
    let (bw, bh) = bounds;
    let dx = dx.round() as i64;
    let dy = dy.round() as i64;
    let min_size = 32i64;
    let mut x = rect.x as i64;
    let mut y = rect.y as i64;
    let mut right = rect.right() as i64;
    let mut bottom = rect.bottom() as i64;

    match handle {
        CropHandle::Move => {
            let w = (right - x).min(bw as i64);
            let h = (bottom - y).min(bh as i64);
            x = (x + dx).clamp(0, bw as i64 - w);
            y = (y + dy).clamp(0, bh as i64 - h);
            right = x + w;
            bottom = y + h;
        }
        CropHandle::Nw => {
            x = (x + dx).clamp(0, (right - min_size).max(0));
            y = (y + dy).clamp(0, (bottom - min_size).max(0));
        }
        CropHandle::Ne => {
            right = (right + dx).clamp((x + min_size).min(bw as i64), bw as i64);
            y = (y + dy).clamp(0, (bottom - min_size).max(0));
        }
        CropHandle::Sw => {
            x = (x + dx).clamp(0, (right - min_size).max(0));
            bottom = (bottom + dy).clamp((y + min_size).min(bh as i64), bh as i64);
        }
        CropHandle::Se => {
            right = (right + dx).clamp((x + min_size).min(bw as i64), bw as i64);
            bottom = (bottom + dy).clamp((y + min_size).min(bh as i64), bh as i64);
        }
    }
    Rect::new(
        x.max(0) as u32,
        y.max(0) as u32,
        (right - x).max(0) as u32,
        (bottom - y).max(0) as u32,
    )
}

/// Width / height of the target label. Only the ratio constrains the crop;
/// the physical output size is applied later in `compose_label`.
const TARGET_ASPECT: f32 = LABEL_WIDTH_MM / LABEL_HEIGHT_MM;

/// Rectangle with the target aspect ratio between an anchor and a pointer,
/// both in source pixels. Used for corner handles and for drawing a new crop.
fn aspect_rect(anchor: egui::Vec2, pointer: egui::Vec2, bounds: (u32, u32)) -> Rect {
    let (bw, bh) = bounds;
    let sx = if pointer.x >= anchor.x { 1.0 } else { -1.0 };
    let sy = if pointer.y >= anchor.y { 1.0 } else { -1.0 };
    let max_w = if sx > 0.0 {
        bw as f32 - anchor.x
    } else {
        anchor.x
    };
    let max_h = if sy > 0.0 {
        bh as f32 - anchor.y
    } else {
        anchor.y
    };
    let min_w = 32.0_f32.min(max_w).min(max_h * TARGET_ASPECT).max(1.0);
    let width = ((pointer.x - anchor.x).abs())
        .max((pointer.y - anchor.y).abs() * TARGET_ASPECT)
        .max(min_w)
        .min(max_w)
        .min(max_h * TARGET_ASPECT);
    let height = width / TARGET_ASPECT;
    let x = if sx > 0.0 { anchor.x } else { anchor.x - width };
    let y = if sy > 0.0 {
        anchor.y
    } else {
        anchor.y - height
    };
    Rect::new(
        x.max(0.0) as u32,
        y.max(0.0) as u32,
        width.max(1.0) as u32,
        height.max(1.0) as u32,
    )
}

fn analyse_crop(page: &SourcePage, rect: &Rect, auto_rotate: bool) -> (Rotation, RotationAnalysis) {
    let cropped = rect.crop(&page.image);
    let words = words_in_rect(&page.words, rect);
    let analysis = analyze_rotation(&cropped, &words);
    let rotation = if auto_rotate {
        analysis.rotation
    } else {
        Rotation::Deg0
    };
    (rotation, analysis)
}

pub fn suggestion_for(
    page: &SourcePage,
    config: &Config,
) -> (CropResult, Rotation, RotationAnalysis) {
    let (w, h) = page.image.dimensions();
    let aspect = w as f32 / h as f32;
    // A PNG/JPEG that already has the target aspect is an exported label.
    // Internal whitespace must not be mistaken for a separator.
    let already_label_image = page.kind == SourceKind::Image && (0.64..=0.70).contains(&aspect);
    let crop = if already_label_image {
        CropResult {
            rect: Rect::new(0, 0, w, h),
            method: CropMethod::FullPage,
            confidence: 0.98,
        }
    } else {
        detect_crop(&page.image, &page.words, config.crop_margin_mm, config.dpi)
    };
    let (rotation, analysis) = analyse_crop(page, &crop.rect, config.auto_rotate);
    (crop, rotation, analysis)
}

pub struct CutterApp {
    config: Config,
    pages: Vec<SourcePage>,
    selected: usize,
    /// Auto-detected crop, kept for the method description.
    crops: Vec<CropResult>,
    /// Actual crop in source pixels; adjustable by the user.
    crop_rects: Vec<Rect>,
    auto_rotations: Vec<Rotation>,
    manual_rotations: Vec<Rotation>,
    analysis: Option<RotationAnalysis>,
    crop_rect_mode: CropRectMode,
    crop_draw_start: Option<egui::Vec2>,
    mode: PreviewMode,
    preview: Option<TextureHandle>,
    source_texture: Option<TextureHandle>,
    preview_key: String,
    source_key: String,
    output_image: Option<RgbaImage>,
    printers: Vec<Printer>,
    printer_choice: String,
    status: String,
    error: Option<String>,
    busy: bool,
    update_available: Option<ReleaseInfo>,
    update_busy: bool,
    tx: Sender<WorkerEvent>,
    rx: Receiver<WorkerEvent>,
}

impl Default for CutterApp {
    fn default() -> Self {
        let config = Config::load();
        let printer_choice = config.last_printer.clone().unwrap_or_default();
        let (tx, rx) = channel();
        let mut app = Self {
            config,
            pages: Vec::new(),
            selected: 0,
            crops: Vec::new(),
            crop_rects: Vec::new(),
            auto_rotations: Vec::new(),
            manual_rotations: Vec::new(),
            analysis: None,
            crop_rect_mode: CropRectMode::AspectLocked,
            crop_draw_start: None,
            mode: PreviewMode::Original,
            preview: None,
            source_texture: None,
            preview_key: String::new(),
            source_key: String::new(),
            output_image: None,
            printers: Vec::new(),
            printer_choice,
            status: "Datei per Drag & Drop oder über „Dateien öffnen“ laden.".to_owned(),
            error: None,
            busy: false,
            update_available: None,
            update_busy: false,
            tx,
            rx,
        };
        app.refresh_printers();
        if app.config.auto_check_updates {
            app.check_updates();
        }
        app
    }
}

impl CutterApp {
    fn refresh_printers(&self) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut printers = printing::list_printers();
            let config = Config::load();
            printing::sort_by_preferences(&mut printers, &config);
            let _ = tx.send(WorkerEvent::Printers(printers));
        });
    }

    fn check_updates(&mut self) {
        self.update_busy = true;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = update::check_latest().map_err(|err| format!("{err:#}"));
            let _ = tx.send(WorkerEvent::UpdateChecked(result));
        });
    }

    fn install_update(&mut self) {
        let Some(release) = self.update_available.clone() else {
            return;
        };
        self.update_busy = true;
        self.status = format!("Lade Update {} …", release.tag_name);
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = update::download_update(&release).map_err(|err| format!("{err:#}"));
            let _ = tx.send(WorkerEvent::UpdateDownloaded(result));
        });
    }

    fn pick_files(&self) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            let files = FileDialog::new()
                .set_title("DHL-Label öffnen")
                .add_filter(
                    "Label-Dateien",
                    &["pdf", "png", "jpg", "jpeg", "tif", "tiff", "webp"],
                )
                .pick_files()
                .unwrap_or_default();
            let _ = tx.send(WorkerEvent::PickedFiles(files));
        });
    }

    fn pick_save_path(&self, suggested_name: String) {
        let tx = self.tx.clone();
        thread::spawn(move || {
            if let Some(path) = FileDialog::new()
                .set_title("PNG speichern")
                .set_file_name(suggested_name)
                .add_filter("PNG", &["png"])
                .save_file()
            {
                let _ = tx.send(WorkerEvent::PickedSave(path));
            }
        });
    }

    fn load_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.status = format!("Lade {} Datei(en) …", paths.len());
        self.error = None;
        let dpi = self.config.dpi;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut pages = Vec::new();
            let mut failures = Vec::new();
            for path in paths {
                match load_file(&path, dpi) {
                    Ok(mut loaded) => pages.append(&mut loaded),
                    Err(err) => failures.push(format!("{}: {err:#}", path.display())),
                }
            }
            let _ = tx.send(WorkerEvent::Loaded { pages, failures });
        });
    }

    fn handle_worker_events(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                WorkerEvent::Loaded { pages, failures } => {
                    self.busy = false;
                    let added = pages.len();
                    for page in &pages {
                        let (crop, rotation, analysis) = suggestion_for(page, &self.config);
                        self.crops.push(crop);
                        self.crop_rects.push(crop.rect);
                        self.auto_rotations.push(rotation);
                        self.manual_rotations.push(Rotation::Deg0);
                        let _ = analysis;
                    }
                    if added > 0 {
                        self.selected = self.pages.len();
                        self.pages.extend(pages);
                        self.mode = PreviewMode::Original;
                        self.preview_key.clear();
                        self.source_key.clear();
                    }
                    self.status = if failures.is_empty() {
                        format!(
                            "{added} Seite(n) geladen. Originalansicht – Ausschnitt mit „Automatisch zuschneiden“ setzen oder direkt im Bild ziehen."
                        )
                    } else {
                        format!("{added} Seite(n) geladen, {} Fehler.", failures.len())
                    };
                    if let Some(first) = failures.first() {
                        self.error = Some(first.clone());
                    }
                }
                WorkerEvent::Printers(printers) => {
                    let choice = self.printer_choice.clone();
                    self.printers = printers;
                    if !self.printers.iter().any(|p| p.name == choice) {
                        self.printer_choice = self
                            .printers
                            .first()
                            .map(|p| p.name.clone())
                            .unwrap_or_default();
                    }
                }
                WorkerEvent::PickedFiles(paths) => self.load_paths(paths),
                WorkerEvent::PickedSave(path) => self.export_current(path),
                WorkerEvent::Exported(path) => {
                    self.busy = false;
                    self.status = format!("PNG gespeichert: {}", path.display());
                }
                WorkerEvent::ExportFailed(err) => {
                    self.busy = false;
                    self.error = Some(err);
                }
                WorkerEvent::Printed => {
                    self.busy = false;
                    self.status = format!("An Drucker „{}“ gesendet.", self.printer_choice);
                }
                WorkerEvent::PrintFailed(err) => {
                    self.busy = false;
                    self.error = Some(err);
                }
                WorkerEvent::UpdateChecked(result) => {
                    self.update_busy = false;
                    match result {
                        Ok(Some(release)) => {
                            self.status = format!("Update {} verfügbar.", release.tag_name);
                            self.update_available = Some(release);
                        }
                        Ok(None) => {
                            self.status = "Kein Update verfügbar.".to_owned();
                            self.update_available = None;
                        }
                        Err(err) => self.error = Some(err),
                    }
                }
                WorkerEvent::UpdateDownloaded(result) => match result {
                    Ok(path) => {
                        if let Err(err) = update::launch_updater(&path) {
                            self.error = Some(format!("{err:#}"));
                            self.update_busy = false;
                        } else {
                            // The updater process now replaces and restarts us.
                            std::process::exit(0);
                        }
                    }
                    Err(err) => {
                        self.error = Some(err);
                        self.update_busy = false;
                    }
                },
            }
        }
    }

    /// Run the full pipeline for the currently selected crop rectangle.
    fn current_output(&self) -> Option<(RgbaImage, Rect, Rotation, RotationAnalysis)> {
        let page = self.pages.get(self.selected)?;
        let rect = *self.crop_rects.get(self.selected)?;
        let (auto, analysis) = analyse_crop(page, &rect, self.config.auto_rotate);
        let manual = self
            .manual_rotations
            .get(self.selected)
            .copied()
            .unwrap_or_default();
        let output = compose_label(
            &rect.crop(&page.image),
            auto.combine(manual),
            self.config.dpi,
            self.config.fit_margin_mm,
        );
        Some((output, rect, auto, analysis))
    }

    fn apply_analysis(&mut self, auto: Rotation, analysis: RotationAnalysis) {
        if self.selected < self.auto_rotations.len() {
            self.auto_rotations[self.selected] = auto;
        }
        self.analysis = Some(analysis);
    }

    fn auto_crop(&mut self) {
        let Some(page) = self.pages.get(self.selected).cloned() else {
            return;
        };
        let (crop, rotation, analysis) = suggestion_for(&page, &self.config);
        self.status = format!("Automatischer Ausschnitt: {}.", crop.method.description());
        if self.selected < self.crops.len() {
            self.crops[self.selected] = crop;
            self.crop_rects[self.selected] = crop.rect;
            self.auto_rotations[self.selected] = rotation;
            self.manual_rotations[self.selected] = Rotation::Deg0;
        }
        self.apply_analysis(rotation, analysis);
        self.mode = PreviewMode::Result;
        self.preview_key.clear();
    }

    fn set_crop_rect_mode(&mut self, mode: CropRectMode) {
        self.crop_rect_mode = mode;
        self.preview_key.clear();
    }

    /// Apply exactly the current yellow rectangle, without re-running detection.
    fn manual_crop(&mut self) {
        if self.pages.is_empty() {
            return;
        }
        self.mode = PreviewMode::Result;
        self.status = "Manueller Ausschnitt übernommen.".to_owned();
        self.preview_key.clear();
    }

    fn set_crop(&mut self, rect: Rect) {
        if self.selected >= self.crop_rects.len() {
            return;
        }
        self.crop_rects[self.selected] = rect;
        self.crops[self.selected] = CropResult {
            rect,
            method: CropMethod::Manual,
            confidence: 1.0,
        };
    }

    fn ensure_source_texture(&mut self, ctx: &egui::Context) {
        let Some(page) = self.pages.get(self.selected) else {
            return;
        };
        let key = format!("{}|{}", self.selected, self.config.dpi);
        if key == self.source_key && self.source_texture.is_some() {
            return;
        }
        self.source_key = key;
        let image = ColorImage::from_rgba_unmultiplied(
            [page.image.width() as usize, page.image.height() as usize],
            page.image.as_raw(),
        );
        self.source_texture =
            Some(ctx.load_texture("source-preview", image, TextureOptions::LINEAR));
    }

    fn recompute(&mut self, ctx: &egui::Context) {
        let Some((output, rect, auto, analysis)) = self.current_output() else {
            return;
        };
        let manual = self
            .manual_rotations
            .get(self.selected)
            .copied()
            .unwrap_or_default();
        let key = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.selected,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            self.config.dpi,
            self.config.fit_margin_mm,
            self.config.auto_rotate,
            manual.cw_steps(),
            self.config.crop_margin_mm
        );
        if key == self.preview_key {
            return;
        }
        self.preview_key = key;
        self.apply_analysis(auto, analysis);
        let (w, h) = output.dimensions();
        let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], output.as_raw());
        self.preview = Some(ctx.load_texture("label-preview", color, TextureOptions::LINEAR));
        self.output_image = Some(output);
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_visuals(match self.config.theme {
            Theme::Dark => egui::Visuals::dark(),
            Theme::Light => egui::Visuals::light(),
        });
    }

    fn ui_drop_hint(&self, ui: &mut egui::Ui) {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(30.0);
                ui.label(egui::RichText::new("📥").size(64.0));
                ui.add_space(8.0);
                ui.heading("Datei hier ablegen");
                ui.label(
                    "PDF, PNG, JPG, TIFF oder WebP – auch mehrere Dateien und mehrseitige PDFs",
                );
            });
        });
    }

    fn save_config(&mut self) {
        self.config.last_printer = Some(self.printer_choice.clone());
        if let Err(err) = self.config.save() {
            self.error = Some(format!("Config konnte nicht gespeichert werden: {err:#}"));
        }
    }

    fn export_current(&mut self, path: PathBuf) {
        let Some((image, _, auto, analysis)) = self.current_output() else {
            self.error = Some("Kein Label zum Exportieren.".to_owned());
            return;
        };
        self.apply_analysis(auto, analysis);
        self.busy = true;
        let tx = self.tx.clone();
        thread::spawn(move || match save_png(&image, &path) {
            Ok(()) => {
                let _ = tx.send(WorkerEvent::Exported(path));
            }
            Err(err) => {
                let _ = tx.send(WorkerEvent::ExportFailed(format!("{err:#}")));
            }
        });
    }

    fn print_current(&mut self) {
        let Some((image, _, auto, analysis)) = self.current_output() else {
            self.error = Some("Kein Label zum Drucken.".to_owned());
            return;
        };
        self.apply_analysis(auto, analysis);
        if self.printer_choice.is_empty() {
            self.error = Some("Kein Drucker ausgewählt.".to_owned());
            return;
        }
        let path =
            std::env::temp_dir().join(format!("dhl-cutter-label-{}.png", std::process::id()));
        if let Err(err) = save_png(&image, &path) {
            self.error = Some(format!("{err:#}"));
            return;
        }
        let printer = self.printer_choice.clone();
        let dpi = self.config.dpi;
        self.busy = true;
        self.status = format!("Drucke auf „{printer}“ …");
        let tx = self.tx.clone();
        thread::spawn(move || match printing::print_png(&path, &printer, dpi) {
            Ok(()) => {
                let _ = tx.send(WorkerEvent::Printed);
            }
            Err(err) => {
                let _ = tx.send(WorkerEvent::PrintFailed(format!("{err:#}")));
            }
        });
    }

    /// Rotate the source page itself, so the original view (and the yellow
    /// crop rectangle) turns with it. The label crop is then detected again
    /// from the rotated, text-aware page.
    fn rotate(&mut self, clockwise: bool) {
        if self.pages.is_empty() || self.selected >= self.pages.len() {
            return;
        }
        let step = if clockwise {
            Rotation::Deg90
        } else {
            Rotation::Deg270
        };
        let dimensions = self.pages[self.selected].image.dimensions();
        let page = &mut self.pages[self.selected];
        page.words = step.apply_to_words(&page.words, dimensions);
        page.image = step.apply(&page.image);

        let (crop, rotation, analysis) = suggestion_for(page, &self.config);
        if self.selected < self.crops.len() {
            self.crops[self.selected] = crop;
            self.crop_rects[self.selected] = crop.rect;
            self.auto_rotations[self.selected] = rotation;
            self.manual_rotations[self.selected] = Rotation::Deg0;
        }
        self.apply_analysis(rotation, analysis);
        self.source_key.clear();
        self.preview_key.clear();
        self.status = format!(
            "Original um {}° gedreht – Ausschnitt neu erkannt.",
            step.degrees()
        );
    }

    fn remove_selected(&mut self) {
        if self.pages.is_empty() {
            return;
        }
        self.pages.remove(self.selected);
        if self.selected < self.crops.len() {
            self.crops.remove(self.selected);
        }
        if self.selected < self.crop_rects.len() {
            self.crop_rects.remove(self.selected);
        }
        if self.selected < self.auto_rotations.len() {
            self.auto_rotations.remove(self.selected);
        }
        if self.selected < self.manual_rotations.len() {
            self.manual_rotations.remove(self.selected);
        }
        self.selected = self.selected.min(self.pages.len().saturating_sub(1));
        self.preview_key.clear();
        self.source_key.clear();
        self.output_image = None;
        self.preview = None;
        self.source_texture = None;
    }

    fn ui_crop_controls(&mut self, ui: &mut egui::Ui) {
        ui.heading("✂️ Zuschneiden");
        ui.horizontal(|ui| {
            if ui.button("✂ Automatisch zuschneiden").clicked() {
                self.auto_crop();
            }
            if ui.button("✏️ Manuell zuschneiden").clicked() {
                self.manual_crop();
            }
        });
        ui.horizontal(|ui| {
            if ui
                .selectable_label(
                    self.crop_rect_mode == CropRectMode::AspectLocked,
                    "🎯 Seitenverhältnis 2:3",
                )
                .clicked()
            {
                self.set_crop_rect_mode(CropRectMode::AspectLocked);
            }
            if ui
                .selectable_label(self.crop_rect_mode == CropRectMode::Free, "✏️ Frei")
                .clicked()
            {
                self.set_crop_rect_mode(CropRectMode::Free);
            }
        });
        ui.horizontal(|ui| {
            if ui
                .selectable_label(self.mode == PreviewMode::Original, "Original")
                .clicked()
            {
                self.mode = PreviewMode::Original;
            }
            if ui
                .selectable_label(self.mode == PreviewMode::Result, "Ergebnis")
                .clicked()
            {
                self.mode = PreviewMode::Result;
            }
        });
        if self.pages.is_empty() {
            ui.label("Keine Datei geladen.");
            return;
        }
        let Some(page) = self.pages.get(self.selected).cloned() else {
            return;
        };
        let bounds = page.image.dimensions();
        let mut rect = self
            .crop_rects
            .get(self.selected)
            .copied()
            .unwrap_or_else(|| Rect::new(0, 0, bounds.0, bounds.1));
        let mut changed = false;
        ui.label("Ausschnitt (Pixel der Originalseite)");
        ui.horizontal(|ui| {
            changed |= ui
                .add(
                    egui::DragValue::new(&mut rect.x)
                        .speed(1)
                        .prefix("X ")
                        .range(0..=bounds.0),
                )
                .changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut rect.y)
                        .speed(1)
                        .prefix("Y ")
                        .range(0..=bounds.1),
                )
                .changed();
        });
        let aspect_locked = self.crop_rect_mode == CropRectMode::AspectLocked;
        ui.horizontal(|ui| {
            let width_changed = ui
                .add(
                    egui::DragValue::new(&mut rect.width)
                        .speed(1)
                        .prefix("B ")
                        .range(32..=bounds.0),
                )
                .changed();
            let height_changed = ui
                .add(
                    egui::DragValue::new(&mut rect.height)
                        .speed(1)
                        .prefix("H ")
                        .range(32..=bounds.1),
                )
                .changed();
            if aspect_locked && width_changed {
                rect.height = (rect.width as f32 / TARGET_ASPECT).round() as u32;
            }
            if aspect_locked && height_changed {
                rect.width = (rect.height as f32 * TARGET_ASPECT).round() as u32;
            }
            changed |= width_changed || height_changed;
        });
        if changed {
            self.set_crop(adjust_crop(rect, 0.0, 0.0, CropHandle::Move, bounds));
        }
        if aspect_locked {
            ui.small("Ausschnitt behält 2:3 – Ecken skalieren, Ausgabe ist immer 100 × 150 mm.");
        } else {
            ui.small("Originalbild: Rechteck ziehen, verschieben oder an den Ecken skalieren.");
        }
        let method = self
            .crops
            .get(self.selected)
            .map(|c| c.method.description())
            .unwrap_or("–");
        ui.label(format!("Erkennung: {method}"));
    }

    fn ui_original(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.ensure_source_texture(ctx);
        let Some(page) = self.pages.get(self.selected) else {
            return;
        };
        let Some(texture) = &self.source_texture else {
            return;
        };
        let (sw, sh) = page.image.dimensions();
        let available = ui.available_rect_before_wrap();
        let scale = ((available.width() - 24.0) / sw as f32)
            .min((available.height() - 90.0) / sh as f32)
            .max(0.01);
        let size = egui::vec2(sw as f32 * scale, sh as f32 * scale);
        // Place the image at an explicitly known rect so the overlay uses
        // exactly the same coordinate space as the rendered image.
        let image_rect = egui::Rect::from_center_size(available.center(), size);
        ui.put(
            image_rect,
            egui::Image::new((texture.id(), size)).fit_to_exact_size(size),
        );
        ui.advance_cursor_after_rect(image_rect);

        let crop = self
            .crop_rects
            .get(self.selected)
            .copied()
            .unwrap_or_else(|| Rect::new(0, 0, sw, sh));
        let crop_screen = egui::Rect::from_min_max(
            image_rect.min + egui::vec2(crop.x as f32 * scale, crop.y as f32 * scale),
            image_rect.min + egui::vec2(crop.right() as f32 * scale, crop.bottom() as f32 * scale),
        );

        let aspect_locked = self.crop_rect_mode == CropRectMode::AspectLocked;
        let corners = [
            (crop_screen.left_top(), CropHandle::Nw, "crop-nw"),
            (crop_screen.right_top(), CropHandle::Ne, "crop-ne"),
            (crop_screen.left_bottom(), CropHandle::Sw, "crop-sw"),
            (crop_screen.right_bottom(), CropHandle::Se, "crop-se"),
        ];
        let mut new_crop = crop;
        let mut consumed = false;
        for (point, handle, id) in corners {
            let handle_rect = egui::Rect::from_center_size(point, egui::vec2(12.0, 12.0));
            let response = ui.interact(handle_rect, ui.scope_id().with(id), egui::Sense::drag());
            if response.dragged() {
                consumed = true;
                let delta = response.drag_delta() / scale;
                if aspect_locked && handle != CropHandle::Move {
                    let anchor = match handle {
                        CropHandle::Nw => egui::vec2(crop.right() as f32, crop.bottom() as f32),
                        CropHandle::Ne => egui::vec2(crop.x as f32, crop.bottom() as f32),
                        CropHandle::Sw => egui::vec2(crop.right() as f32, crop.y as f32),
                        CropHandle::Se | CropHandle::Move => {
                            egui::vec2(crop.x as f32, crop.y as f32)
                        }
                    };
                    let pointer = match handle {
                        CropHandle::Nw => egui::vec2(crop.x as f32, crop.y as f32),
                        CropHandle::Ne => egui::vec2(crop.right() as f32, crop.y as f32),
                        CropHandle::Sw => egui::vec2(crop.x as f32, crop.bottom() as f32),
                        CropHandle::Se | CropHandle::Move => {
                            egui::vec2(crop.right() as f32, crop.bottom() as f32)
                        }
                    } + delta;
                    new_crop = aspect_rect(anchor, pointer, (sw, sh));
                } else {
                    new_crop = adjust_crop(new_crop, delta.x, delta.y, handle, (sw, sh));
                }
            }
        }
        if !consumed {
            let response = ui.interact(
                crop_screen,
                ui.scope_id().with("crop-move"),
                egui::Sense::drag(),
            );
            if response.dragged() {
                consumed = true;
                let delta = response.drag_delta();
                new_crop = adjust_crop(
                    new_crop,
                    delta.x / scale,
                    delta.y / scale,
                    CropHandle::Move,
                    (sw, sh),
                );
            }
        }

        // Dragging outside the current rectangle draws a new one. The
        // interaction areas are strips around the rectangle so corner
        // handles and moving always win over drawing.
        let strips = [
            egui::Rect::from_min_max(
                image_rect.min,
                egui::pos2(crop_screen.min.x, image_rect.max.y),
            ),
            egui::Rect::from_min_max(
                egui::pos2(crop_screen.max.x, image_rect.min.y),
                image_rect.max,
            ),
            egui::Rect::from_min_max(
                egui::pos2(crop_screen.min.x, image_rect.min.y),
                egui::pos2(crop_screen.max.x, crop_screen.min.y),
            ),
            egui::Rect::from_min_max(
                egui::pos2(crop_screen.min.x, crop_screen.max.y),
                egui::pos2(crop_screen.max.x, image_rect.max.y),
            ),
        ];
        let mut draw_response: Option<egui::Response> = None;
        for (index, strip) in strips.iter().enumerate() {
            let response = ui.interact(
                *strip,
                ui.scope_id().with("crop-draw").with(index),
                egui::Sense::drag(),
            );
            if response.dragged() || response.drag_started() || response.drag_stopped() {
                draw_response = Some(response);
            }
        }
        if !consumed && let Some(draw_response) = draw_response {
            if draw_response.drag_started()
                && let Some(pos) = draw_response.interact_pointer_pos()
            {
                self.crop_draw_start = Some(
                    ((pos - image_rect.min) / scale)
                        .clamp(egui::Vec2::ZERO, egui::vec2(sw as f32, sh as f32)),
                );
            }
            if draw_response.dragged()
                && let (Some(start), Some(pos)) =
                    (self.crop_draw_start, draw_response.interact_pointer_pos())
            {
                let end = ((pos - image_rect.min) / scale)
                    .clamp(egui::Vec2::ZERO, egui::vec2(sw as f32, sh as f32));
                new_crop = if aspect_locked {
                    aspect_rect(start, end, (sw, sh))
                } else {
                    let x = start.x.min(end.x) as u32;
                    let y = start.y.min(end.y) as u32;
                    let right = start.x.max(end.x) as u32;
                    let bottom = start.y.max(end.y) as u32;
                    Rect::new(
                        x.min(sw.saturating_sub(32)),
                        y.min(sh.saturating_sub(32)),
                        right.saturating_sub(x).max(32).min(sw - x.min(sw - 1)),
                        bottom.saturating_sub(y).max(32).min(sh - y.min(sh - 1)),
                    )
                };
            }
            if draw_response.drag_stopped() {
                self.crop_draw_start = None;
            }
        }

        let painter = ui.painter();
        let stroke = egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 180, 40));
        painter.line_segment([crop_screen.left_top(), crop_screen.right_top()], stroke);
        painter.line_segment(
            [crop_screen.right_top(), crop_screen.right_bottom()],
            stroke,
        );
        painter.line_segment(
            [crop_screen.right_bottom(), crop_screen.left_bottom()],
            stroke,
        );
        painter.line_segment([crop_screen.left_bottom(), crop_screen.left_top()], stroke);
        for (point, _, _) in corners {
            painter.rect_filled(
                egui::Rect::from_center_size(point, egui::vec2(10.0, 10.0)),
                1.0,
                egui::Color32::from_rgb(255, 180, 40),
            );
        }

        if new_crop != crop {
            self.set_crop(new_crop);
        }
        let hint = if aspect_locked {
            "Ziehen verschiebt, Ecken skalieren mit 2:3"
        } else {
            "Rechteck ziehen, verschieben oder Ecken greifen"
        };
        ui.label(format!(
            "Original: {} × {} px · Ausschnitt: {} × {} px · {hint}",
            sw, sh, crop.width, crop.height
        ));
    }

    fn ui_result(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.recompute(ctx);
        let Some(texture) = &self.preview else {
            ui.centered_and_justified(|ui| {
                ui.label("Kein Label – bitte zuerst „Automatisch zuschneiden“ klicken.");
            });
            return;
        };
        let available = ui.available_size();
        let max_height = (available.y - 70.0).max(200.0);
        let max_width = (available.x - 20.0).max(200.0);
        let scale = (max_height / LABEL_HEIGHT_MM).min(max_width / LABEL_WIDTH_MM);
        let size = egui::vec2(LABEL_WIDTH_MM * scale, LABEL_HEIGHT_MM * scale);
        ui.centered_and_justified(|ui| {
            ui.image((texture.id(), size));
        });

        let (w, h) = output_pixels(self.config.dpi);
        let method = self
            .crops
            .get(self.selected)
            .map(|c| c.method.description())
            .unwrap_or("–");
        ui.label(format!(
            "Vorschau · {w} × {h} px · 100 × 150 mm · Ausschnitt: {method}"
        ));
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("⚙️ Einstellungen");
        ui.strong("Auflösung");
        ui.horizontal(|ui| {
            for dpi in [203u16, 300] {
                if ui
                    .radio(self.config.dpi == dpi, format!("{dpi} DPI"))
                    .clicked()
                {
                    self.config.dpi = dpi;
                    self.save_config();
                }
            }
        });
        let (w, h) = output_pixels(self.config.dpi);
        ui.label(format!("Ausgabe: {w} × {h} px bei 100 × 150 mm"));
        ui.add_space(8.0);
        ui.strong("Weißer Rand im Zielformat");
        if ui
            .add(
                egui::Slider::new(&mut self.config.fit_margin_mm, 0.0..=10.0)
                    .suffix(" mm")
                    .step_by(0.5),
            )
            .changed()
        {
            self.save_config();
        }
        if ui
            .checkbox(&mut self.config.auto_rotate, "Automatische Drehung")
            .changed()
        {
            self.save_config();
        }
        if ui
            .checkbox(
                &mut self.config.auto_check_updates,
                "Beim Start nach Updates suchen",
            )
            .changed()
        {
            self.save_config();
        }

        ui.add_space(10.0);
        ui.heading("🔄 Ausrichtung");
        let auto = self
            .auto_rotations
            .get(self.selected)
            .copied()
            .unwrap_or_default();
        let manual = self
            .manual_rotations
            .get(self.selected)
            .copied()
            .unwrap_or_default();
        ui.label(format!(
            "Erkannt: {}  ·  Manuell: {}",
            auto.label(),
            manual.label()
        ));
        if let Some(analysis) = self.analysis {
            ui.label(format!(
                "Gesamt: {} ({}; {:.0} %)",
                auto.combine(manual).label(),
                analysis.reason,
                analysis.confidence * 100.0
            ));
        }
        ui.horizontal(|ui| {
            if ui.button("↺ 90°").clicked() {
                self.rotate(false);
            }
            if ui.button("↻ 90°").clicked() {
                self.rotate(true);
            }
            if ui.button("Auto").clicked() && self.selected < self.manual_rotations.len() {
                self.manual_rotations[self.selected] = Rotation::Deg0;
            }
        });
    }

    fn ui_printers(&mut self, ui: &mut egui::Ui) {
        ui.heading("🖨️ Drucker");
        if ui.button("Drucker aktualisieren").clicked() {
            self.refresh_printers();
        }
        if self.printers.is_empty() {
            ui.label("Keine Systemdrucker gefunden (CUPS / Get-Printer).");
        }
        let mut favorite_toggle: Option<String> = None;
        let mut selected_printer: Option<String> = None;
        for printer in &self.printers {
            ui.horizontal(|ui| {
                let star = if self.config.is_favorite(&printer.name) {
                    "★"
                } else {
                    "☆"
                };
                if ui.button(star).clicked() {
                    favorite_toggle = Some(printer.name.clone());
                }
                let suffix = if printer.is_default {
                    " (Standard)"
                } else {
                    ""
                };
                if ui
                    .radio(
                        self.printer_choice == printer.name,
                        format!("{}{}", printer.name, suffix),
                    )
                    .clicked()
                {
                    selected_printer = Some(printer.name.clone());
                }
            });
        }
        if let Some(name) = favorite_toggle {
            self.config.toggle_favorite(&name);
            self.save_config();
        }
        if let Some(name) = selected_printer {
            self.printer_choice = name;
            self.save_config();
        }
    }

    fn ui_pages(&mut self, ui: &mut egui::Ui) {
        ui.heading("📁 Dateien / Seiten");
        if self.pages.is_empty() {
            ui.label("Noch keine Datei geladen.");
        }
        let mut remove: Option<usize> = None;
        for (index, page) in self.pages.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(self.selected == index, &page.name)
                    .clicked()
                {
                    self.selected = index;
                    self.preview_key.clear();
                    self.source_key.clear();
                    self.mode = PreviewMode::Original;
                }
                if ui.small_button("✕").clicked() {
                    remove = Some(index);
                }
            });
            let kind = page.kind.label();
            let size = format!("{} × {} px", page.image.width(), page.image.height());
            ui.indent(format!("page-{index}"), |ui| {
                ui.small(kind);
                ui.small(size);
            });
        }
        if let Some(index) = remove {
            self.selected = index;
            self.remove_selected();
        }
    }
}

impl eframe::App for CutterApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme(ctx);
        self.handle_worker_events();
        let dropped: Vec<PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        self.load_paths(dropped);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dragging_files = ctx.input(|input| !input.raw.hovered_files.is_empty());
        let mut check_update_clicked = false;
        let mut install_update_clicked = false;

        Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("✂").size(22.0).strong());
                ui.heading(egui::RichText::new("DHL Label Cutter").strong());
                ui.label(
                    egui::RichText::new("Versandlabels präzise auf 100 × 150 mm zuschneiden")
                        .weak(),
                );
                ui.add_space(12.0);
                if ui.button("📂 Dateien öffnen").clicked() {
                    self.pick_files();
                }
                if ui.button("💾 PNG speichern").clicked() && !self.pages.is_empty() {
                    let stem = self
                        .pages
                        .get(self.selected)
                        .map(export_stem)
                        .unwrap_or_else(|| "label".to_owned());
                    self.pick_save_path(format!("{stem}.png"));
                }
                if ui.button(self.config.theme.label()).clicked() {
                    self.config.theme = self.config.theme.toggle();
                    self.apply_theme(&ctx);
                    self.save_config();
                }
                check_update_clicked = ui.button("🔄 Update prüfen").clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.busy || self.update_busy {
                        ui.spinner();
                    }
                    if let Some(release) = self.update_available.clone() {
                        install_update_clicked = ui.button("⬆ Jetzt installieren").clicked();
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 190, 70),
                            format!("Update {} verfügbar", release.tag_name),
                        );
                    }
                    ui.label(&self.status);
                });
            });
        });

        if check_update_clicked {
            self.check_updates();
        }
        if install_update_clicked {
            self.install_update();
        }

        Panel::left("left")
            .resizable(true)
            .default_size(300.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.group(|ui| self.ui_pages(ui));
                    ui.add_space(8.0);
                    ui.group(|ui| self.ui_crop_controls(ui));
                    ui.add_space(8.0);
                    ui.group(|ui| self.ui_settings(ui));
                    ui.add_space(8.0);
                    ui.group(|ui| self.ui_printers(ui));
                    ui.add_space(8.0);
                });
            });

        Panel::bottom("bottom").show(ui, |ui| {
            ui.horizontal(|ui| {
                let print_enabled = !self.pages.is_empty() && !self.printer_choice.is_empty();
                if ui
                    .add_enabled(print_enabled, egui::Button::new("🖨 Auf Drucker drucken"))
                    .clicked()
                {
                    self.print_current();
                }
                ui.label(format!(
                    "Drucker: {}",
                    if self.printer_choice.is_empty() {
                        "–"
                    } else {
                        &self.printer_choice
                    }
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(error) = self.error.clone() {
                        if ui.small_button("✕").clicked() {
                            self.error = None;
                        }
                        ui.colored_label(egui::Color32::RED, error);
                    } else {
                        ui.label(
                            egui::RichText::new("Bereit")
                                .color(egui::Color32::from_rgb(90, 170, 110)),
                        );
                    }
                });
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::Frame::new()
                .fill(ui.visuals().panel_fill)
                .corner_radius(10.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    if dragging_files {
                        self.ui_drop_hint(ui);
                    } else {
                        match self.mode {
                            PreviewMode::Original => self.ui_original(ui, &ctx),
                            PreviewMode::Result => self.ui_result(ui, &ctx),
                        }
                    }
                });
        });
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        // Settings are saved immediately when changed.
    }

    fn on_exit(&mut self) {
        // Make sure the selected theme (and all other settings) survive exit.
        if let Err(err) = self.config.save() {
            eprintln!("Config konnte nicht gespeichert werden: {err:#}");
        }
    }
}

/// Encode a composed label as PNG bytes.
pub fn png_bytes(image: &RgbaImage) -> anyhow::Result<Vec<u8>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image.clone()).write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

/// Render a source file without starting the UI. Useful for tests and batch mode.
pub fn render_file(
    path: &std::path::Path,
    page_index: usize,
    config: &Config,
) -> anyhow::Result<RgbaImage> {
    let pages = load_file(path, config.dpi)?;
    let page = pages
        .get(page_index)
        .context("Seitenindex außerhalb des Bereichs")?;
    let (crop, _, _) = suggestion_for(page, config);
    let (rotation, _) = analyse_crop(page, &crop.rect, config.auto_rotate);
    Ok(compose_label(
        &crop.rect.crop(&page.image),
        rotation,
        config.dpi,
        config.fit_margin_mm,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_rect_keeps_label_ratio_and_stays_inside_page() {
        let rect = aspect_rect(
            egui::vec2(100.0, 100.0),
            egui::vec2(700.0, 700.0),
            (1000, 1400),
        );
        assert!((rect.aspect() - TARGET_ASPECT).abs() < 0.01, "{rect:?}");
        assert!(rect.x + rect.width <= 1000);
        assert!(rect.y + rect.height <= 1400);

        let near_edge = aspect_rect(
            egui::vec2(950.0, 1300.0),
            egui::vec2(5000.0, 5000.0),
            (1000, 1400),
        );
        assert!(near_edge.x + near_edge.width <= 1000);
        assert!(near_edge.y + near_edge.height <= 1400);
        assert!((near_edge.aspect() - TARGET_ASPECT).abs() < 0.01);
    }
}
