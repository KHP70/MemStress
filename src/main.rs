// Memory Stress Test — modern Windows GUI app that stress tests free RAM.
// Written against egui/eframe 0.38 and sysinfo 0.40 APIs.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod stress;

use std::sync::atomic::Ordering;
use std::time::Instant;

use eframe::egui;
use sysinfo::System;
use stress::{format_bytes, start_test, Event, Pattern, TestHandle, WorkerReport};

#[derive(Clone)]
enum WorkerState {
    Starting,
    Running,
    Done(WorkerReport),
}

struct WorkerStatus {
    id: usize,
    state: WorkerState,
    allocated_mb: usize,
    last_iter: u64,
}

struct MemStress {
    // settings
    threads: usize,
    mem_percent: f32,
    duration_secs: u32,
    pattern: Pattern,
    // runtime
    handle: Option<TestHandle>,
    workers: Vec<WorkerStatus>,
    running: bool,
    started: Option<Instant>,
    log: Vec<String>,
}

impl MemStress {
    fn new() -> Self {
        Self {
            threads: 4,
            mem_percent: 50.0,
            duration_secs: 60,
            pattern: Pattern::Incrementing,
            handle: None,
            workers: Vec::new(),
            running: false,
            started: None,
            log: Vec::new(),
        }
    }

    fn log(&mut self, msg: String) {
        self.log.push(msg);
        if self.log.len() > 300 {
            let drain_n = self.log.len() - 300;
            self.log.drain(0..drain_n);
        }
    }

    /// Read available memory; returns 0 if the system query fails.
    fn available_memory() -> u64 {
        let mut sys = match System::new() {
            Ok(s) => s,
            Err(_) => return 0,
        };
        sys.refresh_memory();
        sys.available_memory()
    }

    fn start(&mut self) {
        let free = Self::available_memory();
        if free == 0 {
            self.log("Could not query system memory — aborting.".into());
            return;
        }
        let free_mb = (free / (1024 * 1024)) as usize;
        let total_mb = (free_mb as f32 * self.mem_percent / 100.0) as usize;
        if total_mb == 0 {
            self.log("Requested memory rounds to 0 MiB — increase the percentage."
                .to_string());
            return;
        }

        self.log(format!(
            "Starting: {} threads, {}% of {} free RAM (~{} MiB), {}s, pattern {}",
            self.threads,
            self.mem_percent,
            format_bytes(free),
            total_mb,
            self.duration_secs,
            self.pattern
        ));

        self.workers = (0..self.threads)
            .map(|id| WorkerStatus {
                id,
                state: WorkerState::Starting,
                allocated_mb: 0,
                last_iter: 0,
            })
            .collect();
        self.handle = Some(start_test(
            self.threads,
            total_mb,
            std::time::Duration::from_secs(self.duration_secs as u64),
            self.pattern,
        ));
        self.running = true;
        self.started = Some(Instant::now());
    }

    fn stop(&mut self) {
        if let Some(h) = &self.handle {
            h.stop.store(true, Ordering::Relaxed);
        }
        self.log("Stop requested — workers finishing current pass...".into());
    }

    fn poll(&mut self) {
        // Collect events first to avoid borrowing self.handle while mutating self.
        let events: Vec<Event> = match &self.handle {
            Some(h) => {
                let mut evs = Vec::new();
                while let Ok(ev) = h.rx.try_recv() {
                    evs.push(ev);
                }
                evs
            }
            None => return,
        };
        for ev in events {
            match ev {
                Event::Allocated { id, mb } => {
                    if let Some(w) = self.workers.iter_mut().find(|w| w.id == id) {
                        w.allocated_mb = mb;
                        w.state = WorkerState::Running;
                    }
                }
                Event::Iteration { id, iter } => {
                    if let Some(w) = self.workers.iter_mut().find(|w| w.id == id) {
                        w.last_iter = iter;
                    }
                }
                Event::Done(r) => {
                    if let Some(w) = self.workers.iter_mut().find(|w| w.id == r.id) {
                        w.state = WorkerState::Done(r.clone());
                    }
                    if r.oom {
                        self.log(format!(
                            "Worker #{} hit OOM after {} MiB.",
                            r.id, r.allocated_mb
                        ));
                    }
                    if r.errors > 0 {
                        self.log(format!(
                            "Worker #{} found {} bit errors!",
                            r.id, r.errors
                        ));
                    }
                }
            }
        }
        if self.running
            && !self.workers.is_empty()
            && self
                .workers
                .iter()
                .all(|w| matches!(w.state, WorkerState::Done(_)))
        {
            self.running = false;
            self.log("Stress test complete.".into());
        }
    }

    fn totals(&self) -> (u64, u64, u64) {
        let mut touched = 0;
        let mut passes = 0;
        let mut errors = 0;
        for w in &self.workers {
            if let WorkerState::Done(r) = &w.state {
                touched += r.bytes_touched;
                passes += r.iterations;
                errors += r.errors;
            }
        }
        (touched, passes, errors)
    }
}

impl eframe::App for MemStress {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        let ctx = ui.ctx().clone();

        let (total, free) = match System::new_all() {
            Ok(mut sys) => {
                sys.refresh_memory();
                (sys.total_memory(), sys.available_memory())
            }
            Err(_) => (0, 0),
        };
        let used = total.saturating_sub(free);

        // Top: memory meters
        egui::Panel::top("mem").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(format!(
                        "RAM   {} / {}",
                        format_bytes(used),
                        format_bytes(total)
                    ));
                    ui.add(
                        egui::ProgressBar::new(used as f32 / total.max(1) as f32)
                            .desired_width(360.0),
                    );
                });
                ui.separator();
                ui.vertical(|ui| {
                    ui.label(format!("Free  {}", format_bytes(free)));
                    ui.add(
                        egui::ProgressBar::new(free as f32 / total.max(1) as f32)
                            .desired_width(360.0)
                            .fill(egui::Color32::from_rgb(80, 200, 120)),
                    );
                });
            });
        });

        // Bottom: log
        egui::Panel::bottom("log").default_size(140.0).show(ui, |ui| {
            ui.label("Log");
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.log {
                        ui.label(line);
                    }
                });
        });

        // Left: controls
        egui::Panel::left("controls")
            .resizable(false)
            .default_size(220.0)
            .show(ui, |ui| {
                ui.heading("Memory Stress Test");
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);

                egui::Grid::new("settings").show(ui, |ui| {
                    ui.add_enabled_ui(!self.running, |ui| {
                        ui.label("Worker threads");
                        ui.add(egui::Slider::new(&mut self.threads, 1..=32));
                        ui.end_row();

                        ui.label("% of free RAM");
                        ui.add(
                            egui::Slider::new(&mut self.mem_percent, 1.0..=95.0).suffix(" %"),
                        );
                        ui.end_row();

                        ui.label("Duration");
                        ui.add(
                            egui::Slider::new(&mut self.duration_secs, 5..=3600).suffix(" s"),
                        );
                        ui.end_row();

                        ui.label("Pattern");
                        egui::ComboBox::from_id_salt("pattern")
                            .selected_text(self.pattern.to_string())
                            .show_ui(ui, |ui| {
                                for p in [
                                    Pattern::Incrementing,
                                    Pattern::Constant,
                                    Pattern::Alternating,
                                    Pattern::WalkingOne,
                                ] {
                                    ui.selectable_value(&mut self.pattern, p, p.to_string());
                                }
                            });
                        ui.end_row();
                    });
                });

                ui.add_space(12.0);
                let btn = if self.running { "Stop" } else { "Start stress test" };
                if ui
                    .add(egui::Button::new(btn).min_size(egui::vec2(150.0, 36.0)))
                    .clicked()
                {
                    if self.running {
                        self.stop();
                    } else {
                        self.start();
                    }
                }

                if let Some(start) = self.started {
                    if self.running {
                        let elapsed = start.elapsed().as_secs().min(u32::MAX as u64) as u32;
                        let remain = self.duration_secs.saturating_sub(elapsed);
                        ui.add_space(10.0);
                        ui.label(format!("Elapsed {elapsed}s · ~{remain}s left"));
                        ui.add(
                            egui::ProgressBar::new(
                                1.0 - remain as f32 / self.duration_secs.max(1) as f32,
                            )
                            .desired_width(150.0),
                        );
                    }
                }
            });

        // Right: workers + totals
        egui::Panel::right("workers")
            .default_size(270.0)
            .show(ui, |ui| {
                ui.heading("Workers");
                ui.add_space(6.0);
                for w in &self.workers {
                    let (label, color) = match &w.state {
                        WorkerState::Starting => {
                            ("allocating...".to_string(), egui::Color32::YELLOW)
                        }
                        WorkerState::Running => (
                            format!("{} MiB · pass {}", w.allocated_mb, w.last_iter),
                            egui::Color32::LIGHT_BLUE,
                        ),
                        WorkerState::Done(r) => {
                            let tag = if r.errors == 0 { "OK" } else { "ERRORS" };
                            let secs = r.elapsed.as_secs_f64();
                            let gbs = if secs > 0.0 {
                                r.bytes_touched as f64 / secs / 1e9
                            } else {
                                0.0
                            };
                            (
                                format!(
                                    "{tag} · {} passes · {} err · {:.1} GB/s",
                                    r.iterations, r.errors, gbs
                                ),
                                if r.errors == 0 {
                                    egui::Color32::GREEN
                                } else {
                                    egui::Color32::RED
                                },
                            )
                        }
                    };
                    ui.horizontal(|ui| {
                        ui.colored_label(color, format!("#{}", w.id));
                        ui.label(label);
                    });
                }
                ui.separator();
                let (touched, passes, errors) = self.totals();
                ui.label(format!(
                    "Allocated: {}",
                    format_bytes(
                        self.workers
                            .iter()
                            .map(|w| w.allocated_mb as u64)
                            .sum::<u64>()
                            * 1024
                            * 1024
                    )
                ));
                ui.label(format!("Touched: {}", format_bytes(touched)));
                ui.label(format!("Passes: {passes}"));
                ui.colored_label(
                    if errors == 0 {
                        egui::Color32::GREEN
                    } else {
                        egui::Color32::RED
                    },
                    format!("Errors: {errors}"),
                );
            });

        // Center: big status
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.heading(if self.running {
                    "Stress test running"
                } else {
                    "Ready"
                });
                ui.add_space(8.0);
                let errors = self.totals().2;
                let status_color = if self.running {
                    egui::Color32::LIGHT_BLUE
                } else if errors > 0 {
                    egui::Color32::RED
                } else {
                    egui::Color32::GREEN
                };
                ui.colored_label(
                    status_color,
                    if errors > 0 {
                        format!("{errors} MEMORY ERRORS DETECTED")
                    } else {
                        "All checks passed".to_string()
                    },
                );
                ui.label("Each worker writes and verifies patterns over its whole buffer.");
                ui.label("Errors suggest unstable memory or overclocking issues.");
            });
        });

        // Keep polling worker events while a test is running.
        if self.running {
            ctx.request_repaint();
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 640.0])
            .with_min_inner_size(egui::vec2(760.0, 520.0))
            .with_title("Memory Stress Test"),
        ..Default::default()
    };
    eframe::run_native(
        "Memory Stress Test",
        options,
        Box::new(|_cc| Ok(Box::new(MemStress::new()))),
    )
}