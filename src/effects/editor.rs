use super::*;
use egui::{emath::Numeric, Ui};
use std::ops::RangeInclusive;

pub(super) fn number<T: Numeric>(
    ui: &mut Ui,
    v: &mut T,
    label: &str,
    range: RangeInclusive<T>,
) -> bool {
    ui.add(egui::Slider::new(v, range).text(label)).changed()
}
pub(super) fn flag(ui: &mut Ui, v: &mut bool, label: &str) -> bool {
    ui.checkbox(v, label).changed()
}
pub(super) fn line(ui: &mut Ui, v: &mut String, label: &str) -> bool {
    ui.label(label);
    ui.text_edit_singleline(v).changed()
}
pub(super) fn multiline(ui: &mut Ui, v: &mut String, label: &str) -> bool {
    ui.label(label);
    ui.text_edit_multiline(v).changed()
}
pub(super) fn color(ui: &mut Ui, v: &mut Color, label: &str) -> bool {
    ui.horizontal(|ui| {
        let changed = ui.color_edit_button_srgba_unmultiplied(v).changed();
        ui.label(label);
        changed
    })
    .inner
}
pub(super) fn pair<T: Numeric>(ui: &mut Ui, v: &mut [T; 2], label: &str) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        let x = ui.add(egui::DragValue::new(&mut v[0])).changed();
        let y = ui.add(egui::DragValue::new(&mut v[1])).changed();
        x || y
    })
    .inner
}
pub(super) fn choice<T: Choice>(ui: &mut Ui, v: &mut T, label: &str) -> bool {
    let old = *v;
    let selected = T::choices()
        .iter()
        .find(|(value, _)| *value == old)
        .map_or("", |(_, label)| *label);
    egui::ComboBox::from_id_salt(label)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for &(value, label) in T::choices() {
                ui.selectable_value(v, value, label);
            }
        })
        .response
        .on_hover_text(label);
    // Keep the label visible even when the selected value alone is ambiguous.
    old != *v
}
pub(super) fn gradient(ui: &mut Ui, g: &mut Gradient) -> bool {
    let mut changed = number(ui, &mut g.angle, "Gradient angle (°)", -360.0..=360.0);
    let mut remove = None;
    let can_remove = g.stops.len() > 2;
    for (i, s) in g.stops.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .color_edit_button_srgba_unmultiplied(&mut s.color)
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut s.position, 0.0..=1.0).text("Position"))
                    .changed();
                if ui
                    .add_enabled(can_remove, egui::Button::new("Remove"))
                    .clicked()
                {
                    remove = Some(i);
                }
            })
        });
    }
    if let Some(i) = remove {
        g.stops.remove(i);
        changed = true;
    }
    if ui.button("Add color stop").clicked() {
        let color = g.stops.last().map_or(WHITE, |s| s.color);
        g.stops.push(GradientStop {
            position: 0.5,
            color,
        });
        changed = true;
    }
    changed
}
pub(super) fn text_style(ui: &mut Ui, s: &mut TextStyle) -> bool {
    let mut c = line(ui, &mut s.font_path, "Font path (empty uses system font)");
    c |= number(ui, &mut s.font_size, "Font size (px)", 1.0..=512.0);
    c |= color(ui, &mut s.color, "Text color");
    c |= choice(ui, &mut s.placement, "Placement");
    c |= pair(ui, &mut s.offset, "Offset X / Y");
    c |= flag(ui, &mut s.auto_hide, "Hide if too large");
    c |= number(ui, &mut s.padding, "Box padding", 0..=256);
    c |= flag(ui, &mut s.background, "Background box");
    if s.background {
        c |= color(ui, &mut s.background_color, "Box color");
    }
    c |= number(ui, &mut s.outline, "Outline width", 0..=64);
    if s.outline > 0 {
        c |= color(ui, &mut s.outline_color, "Outline color");
    }
    c |= flag(ui, &mut s.shadow, "Text shadow");
    if s.shadow {
        c |= pair(ui, &mut s.shadow_offset, "Shadow X / Y");
        c |= color(ui, &mut s.shadow_color, "Shadow color");
    }
    c
}
pub(super) fn margins(ui: &mut Ui, m: &mut [i32; 4]) -> bool {
    let mut c = false;
    ui.horizontal_wrapped(|ui| {
        for (v, label) in m.iter_mut().zip(["Left", "Top", "Right", "Bottom"]) {
            c |= ui
                .add(egui::DragValue::new(v).prefix(format!("{label} ")))
                .changed();
        }
    });
    c
}
pub(super) fn sides(ui: &mut Ui, s: &mut [bool; 4]) -> bool {
    let mut c = false;
    ui.horizontal_wrapped(|ui| {
        for (v, label) in s.iter_mut().zip(["Left", "Top", "Right", "Bottom"]) {
            c |= flag(ui, v, label);
        }
    });
    c
}
pub(super) fn color_matrix(ui: &mut Ui, m: &mut [[f32; 5]; 4]) -> bool {
    let mut c = false;
    egui::Grid::new("color matrix").show(ui, |ui| {
        for label in ["Output", "R", "G", "B", "A", "Bias"] {
            ui.label(label);
        }
        ui.end_row();
        for (row, label) in m.iter_mut().zip(["R", "G", "B", "A"]) {
            ui.label(label);
            for v in row {
                c |= ui.add(egui::DragValue::new(v).speed(0.01)).changed();
            }
            ui.end_row();
        }
    });
    c
}
pub(super) fn kernel(ui: &mut Ui, k: &mut Vec<f32>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        for n in [3usize, 5] {
            if ui
                .selectable_label(k.len() == n * n, format!("{n} × {n}"))
                .clicked()
                && k.len() != n * n
            {
                let mut next = vec![0.; n * n];
                next[n * n / 2] = 1.;
                let old = match k.len() {
                    9 => 3,
                    25 => 5,
                    _ => 0,
                };
                let shared = old.min(n);
                for y in 0..shared {
                    for x in 0..shared {
                        next[(y + (n - shared) / 2) * n + x + (n - shared) / 2] =
                            k[(y + (old - shared) / 2) * old + x + (old - shared) / 2];
                    }
                }
                *k = next;
                changed = true;
            }
        }
    });
    let n = match k.len() {
        9 => 3,
        25 => 5,
        _ => {
            ui.label("Choose a kernel size.");
            return changed;
        }
    };
    egui::Grid::new("kernel").show(ui, |ui| {
        for row in k.chunks_mut(n) {
            for v in row {
                changed |= ui.add(egui::DragValue::new(v).speed(0.1)).changed();
            }
            ui.end_row();
        }
    });
    changed
}

#[derive(Clone, Default)]
struct EditorState {
    preset: usize,
    effect: usize,
    json: String,
    error: String,
}

pub fn presets_ui(ui: &mut Ui, presets: &mut Vec<EffectPreset>, selected: &mut usize) -> bool {
    let id = ui.make_persistent_id("image effect presets");
    let mut state = ui
        .data(|d| d.get_temp::<EditorState>(id))
        .unwrap_or_default();
    let before = *selected;
    *selected = (*selected).min(presets.len().saturating_sub(1));
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        if let Some(p) = presets.get(*selected) {
            egui::ComboBox::from_id_salt(id.with("select"))
                .selected_text(&p.name)
                .show_ui(ui, |ui| {
                    for (i, p) in presets.iter().enumerate() {
                        ui.selectable_value(selected, i, &p.name);
                    }
                });
        }
        if ui.button("New preset").clicked() {
            presets.push(EffectPreset {
                name: "New preset".into(),
                effects: vec![],
            });
            *selected = presets.len() - 1;
            changed = true;
        }
        if ui
            .add_enabled(!presets.is_empty(), egui::Button::new("Duplicate"))
            .clicked()
        {
            let mut p = presets[*selected].clone();
            p.name.push_str(" (copy)");
            presets.insert(*selected + 1, p);
            *selected += 1;
            changed = true;
        }
        if ui
            .add_enabled(!presets.is_empty(), egui::Button::new("Delete preset"))
            .clicked()
        {
            presets.remove(*selected);
            *selected = (*selected).min(presets.len().saturating_sub(1));
            state.effect = 0;
            changed = true;
        }
    });
    if state.preset != *selected {
        state.effect = 0;
        state.preset = *selected;
    }
    if let Some(p) = presets.get_mut(*selected) {
        changed |= line(ui, &mut p.name, "Preset name");
        state.effect = state.effect.min(p.effects.len().saturating_sub(1));
        ui.menu_button("Add effect", |ui| {
            for category in ["Adjustments", "Drawings", "Filters", "Manipulations"] {
                ui.menu_button(category, |ui| {
                    for e in Effect::all_defaults()
                        .into_iter()
                        .filter(|e| e.category() == category)
                    {
                        if ui.button(e.name()).clicked() {
                            p.effects.push((true, e));
                            state.effect = p.effects.len() - 1;
                            changed = true;
                            ui.close_menu();
                        }
                    }
                });
            }
        });
        let mut move_to = None;
        let mut remove = None;
        let len = p.effects.len();
        egui::ScrollArea::vertical()
            .id_salt(id.with("list"))
            .max_height(220.)
            .show(ui, |ui| {
                for (i, (on, e)) in p.effects.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            changed |= ui.checkbox(on, "").on_hover_text("Enable effect").changed();
                            if ui.selectable_label(i == state.effect, e.name()).clicked() {
                                state.effect = i;
                            }
                            if ui
                                .add_enabled(i > 0, egui::Button::new("↑"))
                                .on_hover_text("Move up")
                                .clicked()
                            {
                                move_to = Some((i, i - 1));
                            }
                            if ui
                                .add_enabled(i + 1 < len, egui::Button::new("↓"))
                                .on_hover_text("Move down")
                                .clicked()
                            {
                                move_to = Some((i, i + 1));
                            }
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        })
                    });
                }
            });
        if let Some((i, j)) = move_to {
            p.effects.swap(i, j);
            state.effect = j;
            changed = true;
        }
        if let Some(i) = remove {
            p.effects.remove(i);
            if i < state.effect {
                state.effect -= 1;
            }
            state.effect = state.effect.min(p.effects.len().saturating_sub(1));
            changed = true;
        }
        if let Some((_, effect)) = p.effects.get_mut(state.effect) {
            ui.separator();
            ui.strong(effect.name());
            changed |= ui
                .push_id(
                    (id, "parameters", *selected, state.effect, effect.name()),
                    |ui| effect.ui(ui),
                )
                .inner;
        }
    }
    ui.collapsing("Import / export JSON", |ui| {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!presets.is_empty(), egui::Button::new("Export selected"))
                .clicked()
            {
                match serde_json::to_string_pretty(&presets[*selected]) {
                    Ok(json) => {
                        state.json = json;
                        state.error.clear();
                    }
                    Err(e) => state.error = e.to_string(),
                }
            }
            if ui.button("Import as new preset").clicked() {
                match serde_json::from_str::<EffectPreset>(&state.json) {
                    Ok(p) => {
                        presets.push(p);
                        *selected = presets.len() - 1;
                        state.effect = 0;
                        state.error.clear();
                        changed = true;
                    }
                    Err(e) => state.error = e.to_string(),
                }
            }
        });
        ui.add(
            egui::TextEdit::multiline(&mut state.json)
                .code_editor()
                .desired_rows(5)
                .desired_width(f32::INFINITY),
        );
        if !state.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &state.error);
        }
    });
    ui.data_mut(|d| d.insert_temp(id, state));
    changed || before != *selected
}
