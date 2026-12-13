//! Manual release selection, available from the Debug settings tab.

use super::{theme, App};
use crate::i18n::{t, tf};
use crate::update::{self, PreparedUpdate, Release};
use crossbeam_channel::{Receiver, TryRecvError};
use std::cmp::Ordering;
use std::sync::atomic::Ordering as AtomicOrdering;

enum ResultKind {
    Releases(Vec<Release>),
    Prepared(PreparedUpdate),
}

struct Work {
    label: &'static str,
    result: Receiver<Result<ResultKind, String>>,
}

#[derive(Default)]
pub struct DebugVersions {
    releases: Option<Vec<Release>>,
    work: Option<Work>,
    confirm: Option<Release>,
    prepared: Option<PreparedUpdate>,
    error: Option<String>,
}

impl DebugVersions {
    pub fn show(&mut self, ui: &mut egui::Ui, app: &mut App) {
        self.poll();
        ui.heading(t("Version control"));
        ui.label(tf("Running BTShareX {0}", &[update::CURRENT]));

        if let Some(error) = &self.error {
            ui.colored_label(theme::tokens(ui.ctx()).red.1, error);
        }

        if let Some(tag) = update::installed_for_next_launch() {
            ui.label(tf("BTShareX {0} is ready", &[&tag]));
            ui.label(t("Exit BTShareX from the tray, then launch it again to switch versions."));
            return;
        }

        if let Some(work) = &self.work {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(work.label);
            });
            return;
        }

        if let Some(prepared) = &self.prepared {
            ui.label(tf("Verified release {0}.", &[&prepared.release.tag]));
            if prepared.release.pause_auto_updates() && app.cfg.general.auto_update {
                ui.label(t("Automatic updates will be turned off so your selected version stays installed."));
            }
            ui.horizontal(|ui| {
                if theme::primary(ui, t("Install for next launch")).clicked() {
                    self.error = self.install(app).err();
                }
                if ui.button(t("Discard download")).clicked() {
                    self.prepared = None;
                    self.error = None;
                }
            });
            return;
        }

        if ui.button(t("Check GitHub releases")).clicked() {
            self.start(ui.ctx(), t("Checking GitHub releases…"), || update::releases().map(ResultKind::Releases));
        }

        if let Some(releases) = &self.releases {
            if releases.is_empty() {
                ui.label(t("No verified release packages are available."));
            }
            for release in releases {
                ui.horizontal(|ui| {
                    let action = match release.compare_to_current() {
                        Ordering::Less => t("Downgrade"),
                        Ordering::Equal => t("Reinstall"),
                        Ordering::Greater => t("Upgrade"),
                    };
                    if ui.button(action).clicked() {
                        self.confirm = Some(release.clone());
                    }
                    ui.strong(&release.tag);
                    if release.prerelease {
                        ui.label(t("Pre-release"));
                    }
                    if release.name != release.tag {
                        ui.label(&release.name);
                    }
                });
            }
        }

        if let Some(release) = self.confirm.take() {
            let response = egui::Modal::new(egui::Id::new("debug-version-switch")).show(ui.ctx(), |ui| {
                ui.set_width((ui.ctx().screen_rect().width() - 48.0).clamp(160.0, 390.0));
                ui.heading(tf("Switch to {0}?", &[&release.tag]));
                ui.label(t("BTShareX will verify the official GitHub download before you can install it."));
                ui.label(t("A copy of your current settings is saved before switching. Older releases may have different settings and tools."));
                if release.compare_to_current() == Ordering::Less {
                    ui.label(t("To return from a version without Debug, download the latest installer from GitHub."));
                }
                if release.pause_auto_updates() && app.cfg.general.auto_update {
                    ui.label(t("Automatic updates will be turned off so your selected version stays installed."));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let cancel = ui.button(t("Cancel")).clicked();
                    let confirm = theme::primary(ui, t("Download and verify")).clicked();
                    (cancel, confirm)
                }).inner
            });
            let (cancel, confirm) = response.inner;
            if confirm {
                self.start(ui.ctx(), t("Downloading and verifying…"), move || {
                    update::prepare_release(release).map(ResultKind::Prepared)
                });
            } else if !cancel && !response.should_close() {
                self.confirm = Some(release);
            }
        }
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        label: &'static str,
        run: impl FnOnce() -> Result<ResultKind, String> + Send + 'static,
    ) {
        self.error = None;
        let (send, result) = crossbeam_channel::bounded(1);
        let ctx = ctx.clone();
        let worker = std::thread::Builder::new().name("release-manager".into()).spawn(move || {
            if send.send(run()).is_ok() {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        });
        match worker {
            Ok(_) => self.work = Some(Work { label, result }),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn poll(&mut self) {
        let Some(work) = &self.work else {
            return;
        };
        let result = match work.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(t("The version operation stopped before completing.").into()),
        };
        self.work = None;
        match result {
            Ok(ResultKind::Releases(releases)) => self.releases = Some(releases),
            Ok(ResultKind::Prepared(prepared)) => self.prepared = Some(prepared),
            Err(error) => self.error = Some(error),
        }
    }

    fn install(&mut self, app: &mut App) -> Result<(), String> {
        let prepared = self.prepared.as_ref().expect("installation follows verification");
        let pause = app.cfg.general.auto_update && prepared.release.pause_auto_updates();
        let backup = crate::paths::config_file().with_file_name("Settings.before-version-switch.json");
        app.cfg.naming.auto_increment = super::tasks::increment();
        app.cfg.save(&backup).map_err(|e| format!("Could not back up settings: {e}"))?;
        if pause {
            app.cfg.general.auto_update = false;
        }
        if let Err(e) = app.try_save_config() {
            if pause {
                app.cfg.general.auto_update = true;
            }
            return Err(format!("Could not save settings before switching versions: {e}"));
        }
        if pause {
            update::AUTO.store(false, AtomicOrdering::Relaxed);
        }

        let prepared = self.prepared.take().unwrap();
        match prepared.install() {
            Ok(tag) => {
                crate::config::log::info(&format!("BTShareX {tag} installed for next launch"));
                Ok(())
            }
            Err(error) => {
                if pause {
                    app.cfg.general.auto_update = true;
                    if let Err(e) = app.try_save_config() {
                        app.cfg.general.auto_update = false;
                        return Err(format!("{error}\nCould not restore automatic updates: {e}"));
                    }
                    update::AUTO.store(true, AtomicOrdering::Relaxed);
                }
                Err(error)
            }
        }
    }
}
