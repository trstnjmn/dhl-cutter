use dhl_cutter::app::CutterApp;

fn main() -> eframe::Result<()> {
    let mut options = eframe::NativeOptions::default();
    options.viewport.inner_size = Some(egui::vec2(1220.0, 860.0));
    options.viewport.min_inner_size = Some(egui::vec2(900.0, 600.0));

    eframe::run_native(
        "DHL Label Cutter",
        options,
        Box::new(|_cc| Ok(Box::<CutterApp>::default())),
    )
}
