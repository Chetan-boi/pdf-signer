//! Render a scripted scenario of the real app offscreen and save it as PNG.
//!
//! ```sh
//! SCN_OUT=shot.png SCN_PDF=samples/agreement.pdf \
//!   cargo run -p signer-gui --features screenshots --bin pdf-signer-shots
//! ```
//! See `scenario.rs` for the `SCN_*` variables. Rendering goes through wgpu
//! without a window, so it works on locked or headless machines.

use egui::vec2;
use egui_kittest::Harness;
use signer_gui::app::App;

fn main() {
    let out = std::env::var("SCN_OUT").expect("set SCN_OUT to the output PNG path");
    // SAFETY: single-threaded at this point; the scenario reads it later.
    unsafe { std::env::set_var("SCN_HEADLESS", "1") };
    let width: f32 = std::env::var("SCN_WIDTH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1440.0);
    let height: f32 = std::env::var("SCN_HEIGHT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(900.0);
    let steps: usize = std::env::var("SCN_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(90);
    let mut harness = Harness::builder()
        .with_size(vec2(width, height))
        .with_pixels_per_point(2.0)
        .wgpu()
        .build_eframe(|cc| App::new(cc, Vec::new()));
    harness.run_steps(steps);
    let image = harness.render().expect("render frame");
    image.save(&out).expect("write PNG");
    println!("Wrote {out} ({}x{})", image.width(), image.height());
}
