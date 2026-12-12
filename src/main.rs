use dhl_cutter::app::CutterApp;

fn main() -> eframe::Result<()> {
    match dhl_cutter::core::update::handle_update_arg() {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(err) => eprintln!("Update konnte nicht installiert werden: {err:#}"),
    }

    let mut options = eframe::NativeOptions::default();
    options.viewport.inner_size = Some(egui::vec2(1220.0, 860.0));
    options.viewport.min_inner_size = Some(egui::vec2(900.0, 600.0));

    eframe::run_native(
        "DHL Label Cutter",
        options,
        Box::new(|_cc| Ok(Box::<CutterApp>::default())),
    )
}
