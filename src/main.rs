#![windows_subsystem = "windows"]

mod convert;
mod usb;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Same red as the icon (#E20612).
const LOGO_RED: egui::Color32 = egui::Color32::from_rgb(226, 6, 18);

/// The LG1050_JW font, used for the "XPS" name at the top (same font as the icon and PDFres).
fn logo_family() -> egui::FontFamily {
    egui::FontFamily::Name("lg1050".into())
}

fn install_logo_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "LG1050_JW".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/LG1050_JW.ttf"))),
    );
    fonts.families.insert(logo_family(), vec!["LG1050_JW".to_owned()]);
    ctx.set_fonts(fonts);
}

enum Msg {
    Done { file: PathBuf, result: Result<Vec<PathBuf>, String> },
    Finished,
}

struct App {
    files: Vec<PathBuf>,
    same_folder: bool,
    out_dir: Option<PathBuf>,
    quality: u8,
    log: Vec<(bool, String)>,
    rx: Option<Receiver<Msg>>,
    scan_rx: Option<Receiver<(Vec<PathBuf>, Vec<PathBuf>)>>,
    progress: (usize, usize),
}

impl App {
    fn new(initial: Vec<PathBuf>) -> Self {
        let mut app = Self {
            files: Vec::new(),
            same_folder: true,
            out_dir: None,
            quality: 100,
            log: Vec::new(),
            rx: None,
            scan_rx: None,
            progress: (0, 0),
        };
        app.add_paths(initial);
        app
    }

    fn busy(&self) -> bool {
        self.rx.is_some() || self.scan_rx.is_some()
    }

    /// Adds files; folders are searched (one level) for .xps files.
    fn add_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for p in paths {
            if p.is_dir() {
                let mut found: Vec<PathBuf> = std::fs::read_dir(&p)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|f| is_xps(f))
                    .collect();
                found.sort();
                for f in found {
                    self.push_file(f);
                }
            } else if is_xps(&p) {
                self.push_file(p);
            }
        }
    }

    fn push_file(&mut self, f: PathBuf) {
        if !self.files.contains(&f) {
            self.files.push(f);
        }
    }

    /// Searches all USB drives for XPS files in a background thread.
    fn scan_usb(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        self.log.clear();
        std::thread::spawn(move || {
            let drives = usb::usb_drives();
            let mut found = Vec::new();
            for d in &drives {
                usb::find_xps(d, &mut found);
            }
            let _ = tx.send((drives, found));
            ctx.request_repaint();
        });
        self.scan_rx = Some(rx);
    }

    fn poll_scan(&mut self) {
        let Some(rx) = &self.scan_rx else { return };
        let Ok((drives, found)) = rx.try_recv() else { return };
        self.scan_rx = None;
        if drives.is_empty() {
            self.log.push((false, "No USB drive found. Plug in the USB stick and try again.".into()));
            return;
        }
        let names: Vec<String> = drives.iter().map(|d| d.display().to_string()).collect();
        let before = self.files.len();
        for f in found.iter().cloned() {
            self.push_file(f);
        }
        let added = self.files.len() - before;
        self.log.push((
            !found.is_empty(),
            format!("USB {}: {} XPS file(s) found, {added} added to the list.", names.join(" "), found.len()),
        ));
    }

    fn start(&mut self, ctx: &egui::Context) {
        let files = self.files.clone();
        let opts = convert::Options {
            quality: self.quality,
            out_dir: if self.same_folder { None } else { self.out_dir.clone() },
        };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        self.progress = (0, files.len());
        self.log.clear();
        std::thread::spawn(move || {
            for file in files {
                let result = convert::convert_file(&file, &opts);
                let _ = tx.send(Msg::Done { file, result });
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::Finished);
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        let mut finished = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Done { file, result } => {
                    self.progress.0 += 1;
                    let name = file_name(&file);
                    match result {
                        Ok(outs) => {
                            let list: Vec<String> = outs.iter().map(|o| file_name(o)).collect();
                            self.log.push((true, format!("{name}  ->  {}", list.join(", "))));
                        }
                        Err(e) => self.log.push((false, format!("{name}: {e}"))),
                    }
                }
                Msg::Finished => finished = true,
            }
        }
        if finished {
            let ok = self.log.iter().filter(|(ok, _)| *ok).count();
            let failed = self.log.len() - ok;
            self.log.push((failed == 0, format!("Finished: {ok} converted, {failed} failed.")));
            self.rx = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.poll();
        self.poll_scan();

        // Files dropped onto the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && !self.busy() {
            self.add_paths(dropped);
        }

        egui::Panel::bottom("status").show(root, |ui| {
            ui.horizontal(|ui| {
                if self.scan_rx.is_some() {
                    ui.spinner();
                    ui.label("Searching USB drives...");
                } else if self.busy() {
                    ui.label(format!("Converting {}/{}...", self.progress.0, self.progress.1));
                } else {
                    ui.label(format!("{} file(s) in list", self.files.len()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak(format!("v{VERSION}"));
                });
            });
        });

        egui::CentralPanel::default().show(root, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("XPS").family(logo_family()).size(34.0).color(LOGO_RED));
                ui.add_space(6.0);
                ui.weak("XPS to JPG converter");
            });            ui.add_space(6.0);

            ui.add_enabled_ui(!self.busy(), |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Add files...").clicked() {
                        if let Some(files) = rfd::FileDialog::new()
                            .add_filter("XPS documents", &["xps", "oxps"])
                            .set_title("Select XPS files")
                            .pick_files()
                        {
                            self.add_paths(files);
                        }
                    }
                    if ui.button("Add folder...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().set_title("Select folder with XPS files").pick_folder() {
                            self.add_paths([dir]);
                        }
                    }
                    if ui.button("USB").on_hover_text("Search all USB drives for XPS files").clicked() {
                        self.scan_usb(ctx);
                    }
                    if ui.button("Clear list").clicked() {
                        self.files.clear();
                        self.log.clear();
                    }
                });

                ui.add_space(4.0);
                let list_height = (ui.available_height() * 0.45).max(80.0);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_min_height(list_height);
                    ui.set_width(ui.available_width());
                    if self.files.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(list_height / 2.0 - 10.0);
                            ui.weak("Drop .xps files or folders here, or use 'Add files...' or 'USB'");
                        });
                    } else {
                        let mut remove = None;
                        egui::ScrollArea::vertical().id_salt("files").max_height(list_height).show(ui, |ui| {
                            for (i, f) in self.files.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui.small_button("x").on_hover_text("Remove").clicked() {
                                        remove = Some(i);
                                    }
                                    ui.label(file_name(f)).on_hover_text(f.display().to_string());
                                });
                            }
                        });
                        if let Some(i) = remove {
                            self.files.remove(i);
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Output:");
                    ui.radio_value(&mut self.same_folder, true, "Same folder as XPS file");
                    ui.radio_value(&mut self.same_folder, false, "Other folder");
                });
                if !self.same_folder {
                    ui.horizontal(|ui| {
                        if ui.button("Choose...").clicked() {
                            if let Some(dir) = rfd::FileDialog::new().set_title("Output folder").pick_folder() {
                                self.out_dir = Some(dir);
                            }
                        }
                        match &self.out_dir {
                            Some(d) => ui.label(d.display().to_string()),
                            None => ui.colored_label(ui.visuals().warn_fg_color, "no folder chosen"),
                        };
                    });
                }
                ui.horizontal(|ui| {
                    ui.label("JPG quality:");
                    ui.add(egui::Slider::new(&mut self.quality, 50..=100));
                });

                ui.add_space(6.0);
                let can_start = !self.files.is_empty() && (self.same_folder || self.out_dir.is_some());
                if ui
                    .add_enabled(can_start, egui::Button::new("Convert to JPG").min_size(egui::vec2(140.0, 28.0)))
                    .clicked()
                {
                    self.start(ctx);
                }
            });

            if self.busy() && self.progress.1 > 0 {
                ui.add(egui::ProgressBar::new(self.progress.0 as f32 / self.progress.1 as f32).show_percentage());
            }

            ui.add_space(6.0);
            egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).show(ui, |ui| {
                for (ok, line) in &self.log {
                    if *ok {
                        ui.label(line);
                    } else {
                        ui.colored_label(ui.visuals().error_fg_color, line);
                    }
                }
            });
        });
    }
}

fn is_xps(p: &Path) -> bool {
    p.is_file() && has_xps_ext(p)
}

fn has_xps_ext(p: &Path) -> bool {
    p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("xps") || e.eq_ignore_ascii_case("oxps"))
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Title bar / taskbar icon (same picture as the .exe icon).
fn window_icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("embedded icon")
        .into_rgba8();
    let (width, height) = img.dimensions();
    egui::IconData { rgba: img.into_raw(), width, height }
}

fn main() -> eframe::Result<()> {
    // Files/folders passed on the command line (e.g. dragged onto the .exe) are preloaded.
    let initial: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("XPS to JPG Converter v{VERSION}"))
            .with_inner_size([640.0, 560.0])
            .with_min_inner_size([460.0, 380.0])
            .with_drag_and_drop(true)
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "XPS to JPG Converter",
        options,
        Box::new(move |cc| {
            install_logo_font(&cc.egui_ctx);
            Ok(Box::new(App::new(initial)))
        }),
    )
}
