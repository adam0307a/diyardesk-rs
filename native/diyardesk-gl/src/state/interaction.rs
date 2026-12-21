use super::tools::{eval_math_expr, eval_unit_conversion};
use super::{AppState, CalEvent, DragInfo, Rect, TaskItem, TextField, WidgetId};
use std::time::Instant;

impl AppState {
    pub fn eval_cmd(&mut self) {
        let prev_empty = self.cmd_result.is_empty();
        let q = self.cmd_input.trim();
        self.cmd_has_apply = false;
        if q.is_empty() {
            self.cmd_result.clear();
            if !prev_empty { self.recompute_layout(); }
            return;
        }
        let ql = q.to_lowercase();
        if ql.starts_with("/todo ") {
            let body = q[6..].trim();
            if !body.is_empty() {
                self.cmd_result = format!("Yeni görev: {body}");
                self.cmd_has_apply = true;
                if prev_empty { self.recompute_layout(); }
                return;
            }
        }
        if let Some(conv) = eval_unit_conversion(q) {
            self.cmd_result = conv;
            if prev_empty { self.recompute_layout(); }
            return;
        }
        if let Some(val) = eval_math_expr(q) {
            let s = format!("{val:.6}");
            let trimmed = s.trim_end_matches('0').trim_end_matches('.');
            self.cmd_result = format!("= {trimmed}");
            if prev_empty { self.recompute_layout(); }
            return;
        }
        // Offline search in events & tasks
        if let Some(ev) = self.events.iter().find(|e| e.title.to_lowercase().contains(&ql)) {
            self.cmd_result = format!("{} · {}", ev.time, ev.title);
        } else if let Some(tk) = self.tasks.iter().find(|t| t.text.to_lowercase().contains(&ql)) {
            self.cmd_result = format!("{} {}", if tk.done { "✓" } else { "○" }, tk.text);
        } else {
            self.cmd_result.clear();
        }
        if prev_empty != self.cmd_result.is_empty() {
            self.recompute_layout();
        }
    }

    pub fn apply_cmd_todo(&mut self) {
        let q = self.cmd_input.trim().to_string();
        if q.to_lowercase().starts_with("/todo ") {
            let body = q[6..].trim().to_string();
            if !body.is_empty() {
                self.add_task(body);
                self.cmd_input.clear();
                self.cmd_has_apply = false;
                self.cmd_result = "Görevlere eklendi ✓".into();
                self.recompute_layout();
            }
        }
    }

    pub fn add_task(&mut self, text: String) {
        let clean = text.trim();
        if clean.is_empty() { return; }
        self.tasks.insert(0, TaskItem {
            text: clean.chars().take(72).collect(),
            done: false,
            star: false,
        });
        self.save_persisted();
    }

    pub fn submit_new_event(&mut self) {
        let title = self.ev_title_input.trim().to_string();
        if title.is_empty() { return; }
        let raw_time = self.ev_time_input.trim().to_string();
        let time = if raw_time.is_empty() { "Tüm gün".into() } else { raw_time };
        self.events.push(CalEvent {
            day: self.selected_day,
            month: self.view_month,
            year: self.view_year,
            time,
            title: title.chars().take(48).collect(),
            color_idx: self.events.len() % 4,
        });
        self.ev_title_input.clear();
        self.ev_form_open = false;
        self.set_active_field(TextField::None);
        self.save_persisted();
        self.recompute_layout();
    }

    // kind: 0 = text insert, 1 = special key (vk: 0x08 Backspace, 0x0D Enter, 0x1B Escape, 0x01 Ctrl+A clear)
    pub fn handle_key(&mut self, kind: i32, vk: i32, text: &str) {
        if self.active_field == TextField::None {
            return;
        }
        self.caret_blink = 0.0;
        if kind == 1 {
            match vk {
                0x1B => {
                    self.set_active_field(TextField::None);
                }
                0x08 | 0x2E => {
                    match self.active_field {
                        TextField::Cmd => { self.cmd_input.pop(); self.eval_cmd(); }
                        TextField::Note => { self.note_text.pop(); self.schedule_save(); }
                        TextField::TaskNew => { self.task_input.pop(); }
                        TextField::EventTime => { self.ev_time_input.pop(); }
                        TextField::EventTitle => { self.ev_title_input.pop(); }
                        TextField::None => {}
                    }
                }
                0x41 => {
                    // Ctrl+A: clear active field for quick replacement
                    match self.active_field {
                        TextField::Cmd => { self.cmd_input.clear(); self.eval_cmd(); }
                        TextField::Note => { self.note_text.clear(); self.schedule_save(); }
                        TextField::TaskNew => { self.task_input.clear(); }
                        TextField::EventTime => { self.ev_time_input.clear(); }
                        TextField::EventTitle => { self.ev_title_input.clear(); }
                        TextField::None => {}
                    }
                }
                0x0D => {
                    match self.active_field {
                        TextField::Cmd => {
                            if self.cmd_has_apply { self.apply_cmd_todo(); }
                        }
                        TextField::Note => {
                            if self.note_text.chars().count() < 260 {
                                self.note_text.push('\n');
                                self.schedule_save();
                            }
                        }
                        TextField::TaskNew => {
                            let s = std::mem::take(&mut self.task_input);
                            self.add_task(s);
                        }
                        TextField::EventTime => {
                            self.set_active_field(TextField::EventTitle);
                        }
                        TextField::EventTitle => {
                            self.submit_new_event();
                        }
                        TextField::None => {}
                    }
                }
                _ => {}
            }
            return;
        }

        if kind == 0 && !text.is_empty() {
            match self.active_field {
                TextField::Cmd => {
                    for ch in text.chars() {
                        if !ch.is_control() && self.cmd_input.chars().count() < 64 {
                            self.cmd_input.push(ch);
                        }
                    }
                    self.eval_cmd();
                }
                TextField::Note => {
                    for ch in text.chars() {
                        if (!ch.is_control() || ch == '\n') && self.note_text.chars().count() < 260 {
                            self.note_text.push(ch);
                        }
                    }
                    self.schedule_save();
                }
                TextField::TaskNew => {
                    for ch in text.chars() {
                        if !ch.is_control() && self.task_input.chars().count() < 64 {
                            self.task_input.push(ch);
                        }
                    }
                }
                TextField::EventTime => {
                    for ch in text.chars() {
                        if (ch.is_ascii_digit() || ch == ':') && self.ev_time_input.chars().count() < 5 {
                            self.ev_time_input.push(ch);
                        }
                    }
                }
                TextField::EventTitle => {
                    for ch in text.chars() {
                        if !ch.is_control() && self.ev_title_input.chars().count() < 48 {
                            self.ev_title_input.push(ch);
                        }
                    }
                }
                TextField::None => {}
            }
        }
    }

    // kind: 0=move, 1=down, 2=up, 3=leave
    pub fn handle_mouse(&mut self, kind: i32, x: f32, y: f32) -> bool {
        if kind == 3 {
            self.pointer_active = false;
            self.drag = None;
            self.seeking_media = false;
            self.studio.handle_mouse(3, 0.0, 0.0, 1.0, 1.0);
            self.quiet_snow.on_pointer_leave();
            self.claymorph.on_pointer_leave();
            self.neobrutalism.on_pointer_leave();
            self.liquidglass.on_pointer_leave();
            self.solar_system.handle_mouse(3, 0.0, 0.0);
            self.thinking_orbs.handle_mouse(3, 0.0, 0.0);
            self.ai_mascots.handle_mouse(3, 0.0, 0.0);
            self.cat_shore.handle_mouse(3, 0.0, 0.0);
            self.persephone.handle_mouse(3, 0.0, 0.0);
            self.eye_within_words.handle_mouse(3, 0.0, 0.0);
            self.cosmic_eye.handle_mouse(3, 0.0, 0.0);
            self.ascii_clownfish.handle_mouse(3, 0.0, 0.0);
            self.ascii_jellyfish.handle_mouse(3, 0.0, 0.0);
            self.ascii_shark.handle_mouse(3, 0.0, 0.0);
            self.ascii_lotus.handle_mouse(3, 0.0, 0.0);
            self.ascii_cat_knight.handle_mouse(3, 0.0, 0.0);
            self.turkish_flag.handle_mouse(3, 0.0, 0.0);
            self.lull_focus.handle_mouse(3, 0.0, 0.0, self.media.active);
            self.lily.handle_mouse(3, 0.0, 0.0);
            self.lavalamp.handle_mouse(3, 0.0, 0.0);
            return false;
        }
        self.pointer_x = x;
        self.pointer_y = y;
        self.pointer_active = true;

        if self.is_studio_glass_theme() {
            let cw = self.css_w();
            let ch = self.css_h();
            let (handled, rects_changed) = self.studio.handle_mouse(kind, x, y, cw, ch);
            if rects_changed {
                self.emit_ui_rects();
            }
            return handled;
        }

        if self.is_quiet_snow_theme() {
            match kind {
                0 => self.quiet_snow.on_pointer_move(x, y, None),
                1 => self.quiet_snow.on_pointer_down(x, y),
                2 => self.quiet_snow.on_pointer_up(),
                _ => {}
            }
            return false;
        }
        if self.is_claymorph_theme() {
            match kind {
                0 => self.claymorph.on_pointer_move(x, y),
                1 => self.claymorph.on_pointer_down(x, y),
                2 => self.claymorph.on_pointer_up(),
                _ => {}
            }
            return false;
        }
        if self.is_neobrutalism_theme() {
            match kind {
                0 => self.neobrutalism.on_pointer_move(x, y),
                1 => self.neobrutalism.on_pointer_down(x, y),
                2 => self.neobrutalism.on_pointer_up(),
                _ => {}
            }
            return false;
        }
        if self.is_liquidglass_theme() {
            match kind {
                0 => self.liquidglass.on_pointer_move(x, y),
                1 => self.liquidglass.on_pointer_down(x, y),
                2 => self.liquidglass.on_pointer_up(),
                _ => {}
            }
            return false;
        }
        if self.is_zen_archipelago_theme() {
            if kind == 1 {
                self.zen_archipelago.on_pointer_down(x as f64, y as f64);
            }
            return false;
        }
        if self.is_beach_theme() {
            if kind == 1 {
                self.beach.add_ripple_if_water(x, y, 1.0);
            }
            return false;
        }
        if self.is_voxelcraft_theme() {
            if kind == 1 {
                self.voxelcraft.pop_block_break(x, y);
            }
            return false;
        }
        if self.is_desert_theme() {
            if kind == 1 {
                let on_water = self.desert.is_on_water(x, y);
                self.desert.tap(x, y, on_water);
            }
            return false;
        }
        if self.is_aurora_theme() {
            if kind == 1 {
                self.aurora.add_ripple_if_ice(x, y, 1.0);
            }
            return false;
        }
        if self.is_strike_theme() {
            if kind == 0 || kind == 1 {
                self.strike.handle_pointer(kind == 1, x, y);
            }
            return false;
        }
        if self.is_roach_theme() {
            return self.roach.handle_mouse(kind, x as f64, y as f64);
        }
        if self.is_rosebrook_theme() {
            if kind == 1 {
                self.rosebrook.on_pointer_down(x as f64, y as f64);
            }
            return false;
        }
        if self.is_polarnight_theme() {
            if kind == 1 {
                self.polarnight.add_ripple(x as f64, y as f64);
            }
            return false;
        }
        if self.is_neumorph_theme() {
            match kind {
                0 => self.neumorph.on_pointer_move(x, y),
                1 => self.neumorph.on_pointer_down(x, y),
                2 => self.neumorph.on_pointer_up(),
                _ => self.neumorph.on_pointer_leave(),
            }
            return false;
        }
        if self.is_istanbul_theme() {
            return self.istanbul.handle_mouse(kind, x, y);
        }
        if self.is_solar_system_theme() {
            let was_paused = self.solar_system.orbit_paused;
            let handled = self.solar_system.handle_mouse(kind, x, y);
            if self.solar_system.orbit_paused != was_paused {
                if let Some(ev) = self.solar_system.poll_move_icons_json(0.0, self.dpi_scale) {
                    self.outbox.retain(|m| !m.contains("\"t\":\"moveIcons\""));
                    self.outbox.push_back(ev);
                }
                self.emit_ui_rects();
            }
            return handled;
        }
        if self.is_thinking_orbs_theme() {
            return self.thinking_orbs.handle_mouse(kind, x, y);
        }
        if self.is_ai_mascots_theme() {
            return self.ai_mascots.handle_mouse(kind, x, y);
        }
        if self.is_cat_shore_theme() {
            let handled = self.cat_shore.handle_mouse(kind, x, y);
            for ev in self.cat_shore.drain_events() {
                self.outbox.push_back(ev);
            }
            if kind == 1 {
                self.emit_ui_rects();
            }
            return handled;
        }
        if self.is_persephone_theme() {
            return self.persephone.handle_mouse(kind, x, y);
        }
        if self.is_eye_within_words_theme() {
            return self.eye_within_words.handle_mouse(kind, x, y);
        }
        if self.is_cosmic_eye_theme() {
            return self.cosmic_eye.handle_mouse(kind, x, y);
        }
        if self.is_ascii_clownfish_theme() {
            return self.ascii_clownfish.handle_mouse(kind, x, y);
        }
        if self.is_ascii_jellyfish_theme() {
            return self.ascii_jellyfish.handle_mouse(kind, x, y);
        }
        if self.is_ascii_shark_theme() {
            return self.ascii_shark.handle_mouse(kind, x, y);
        }
        if self.is_ascii_lotus_theme() {
            return self.ascii_lotus.handle_mouse(kind, x, y);
        }
        if self.is_ascii_cat_knight_theme() {
            return self.ascii_cat_knight.handle_mouse(kind, x, y);
        }
        if self.is_turkish_flag_theme() {
            return self.turkish_flag.handle_mouse(kind, x, y);
        }
        if self.is_lull_focus_theme() {
            let (handled, rects_changed) =
                self.lull_focus.handle_mouse(kind, x, y, self.media.active);
            for ev in self.lull_focus.drain_events() {
                self.outbox.push_back(ev);
            }
            if rects_changed {
                self.emit_ui_rects();
            }
            return handled;
        }
        if self.is_lily_theme() {
            return self.lily.handle_mouse(kind, x, y);
        }
        if self.is_lavalamp_theme() {
            return self.lavalamp.handle_mouse(kind, x, y);
        }

        if kind == 0 {
            if self.seeking_media {
                self.seek_media_at(x);
                return true;
            }
            if let Some(d) = self.drag {
                let w = self.css_w();
                let h = self.css_h();
                let idx = Self::widget_index(d.wid);
                let rect = self.rect_mut(d.wid);
                let nx = (x - d.offset_x).clamp(8.0, (w - rect.w - 8.0).max(8.0)).round();
                let ny = (y - d.offset_y).clamp(8.0, (h - rect.h - 8.0).max(8.0)).round();
                rect.x = nx;
                rect.y = ny;
                self.custom_pos[idx] = Some((nx / w.max(1.0), ny / h.max(1.0)));
                return true;
            }
            return false;
        }

        if kind == 2 {
            let was_drag = self.drag.is_some();
            let was_active = was_drag || self.seeking_media;
            self.drag = None;
            self.seeking_media = false;
            if was_drag {
                self.save_persisted();
                self.emit_ui_rects();
            }
            return was_active;
        }

        if kind == 1 && !self.is_impulse_theme() {
            return false;
        }

        // ---- kind == 1 (mouse down) ----
        // 1. Check text input fields first!
        if self.widget_visible(WidgetId::Tools) && self.tools_tab == 0 && self.hit_cmd_input.contains(x, y) {
            self.set_active_field(TextField::Cmd);
            return true;
        }
        if self.widget_visible(WidgetId::Tools) && self.tools_tab == 1 && self.hit_note_area.contains(x, y) {
            self.set_active_field(TextField::Note);
            return true;
        }
        if self.widget_visible(WidgetId::Tasks) && self.hit_task_input.contains(x, y) {
            self.set_active_field(TextField::TaskNew);
            return true;
        }
        if self.widget_visible(WidgetId::Calendar) && self.ev_form_open {
            if self.hit_cal_ev_time.contains(x, y) {
                self.set_active_field(TextField::EventTime);
                return true;
            }
            if self.hit_cal_ev_title.contains(x, y) {
                self.set_active_field(TextField::EventTitle);
                return true;
            }
            if self.hit_cal_ev_submit.contains(x, y) {
                self.submit_new_event();
                return true;
            }
        }

        // Clicking anywhere else clears active text focus (except submit buttons handled below)
        let keep_focus_btn = (self.widget_visible(WidgetId::Tasks) && self.hit_task_submit.contains(x, y))
            || (self.widget_visible(WidgetId::Tools) && self.tools_tab == 0 && self.hit_cmd_apply.contains(x, y));
        if !keep_focus_btn && self.active_field != TextField::None {
            self.set_active_field(TextField::None);
        }

        // 2. Clock buttons
        if self.widget_visible(WidgetId::Clock) {
            if self.hit_clock_toggle.contains(x, y) {
                self.params.clock_style = if self.params.clock_style == 0 { 1 } else { 0 };
                self.recompute_layout();
                return true;
            }
            if self.hit_clock_reset.contains(x, y) {
                self.custom_pos = [None; 5];
                self.save_persisted();
                self.recompute_layout();
                return true;
            }
        }

        // 3. Music player controls
        if self.widget_visible(WidgetId::Media) {
            if self.hit_media_play.contains(x, y) {
                self.outbox.push_back(r#"{"t":"mediaCmd","action":"toggle","pos":0}"#.into());
                return true;
            }
            if self.hit_media_prev.contains(x, y) {
                self.outbox.push_back(r#"{"t":"mediaCmd","action":"prev","pos":0}"#.into());
                return true;
            }
            if self.hit_media_next.contains(x, y) {
                self.outbox.push_back(r#"{"t":"mediaCmd","action":"next","pos":0}"#.into());
                return true;
            }
            if self.hit_media_wave.contains(x, y) {
                self.seeking_media = true;
                self.seek_media_at(x);
                return true;
            }
        }

        // 4. Calendar controls
        if self.widget_visible(WidgetId::Calendar) {
            if self.hit_cal_add_toggle.contains(x, y) {
                self.ev_form_open = !self.ev_form_open;
                if self.ev_form_open {
                    self.set_active_field(TextField::EventTitle);
                } else {
                    self.set_active_field(TextField::None);
                }
                self.recompute_layout();
                return true;
            }
            if self.hit_cal_prev.contains(x, y) {
                if self.view_month == 1 { self.view_month = 12; self.view_year -= 1; }
                else { self.view_month -= 1; }
                return true;
            }
            if self.hit_cal_next.contains(x, y) {
                if self.view_month == 12 { self.view_month = 1; self.view_year += 1; }
                else { self.view_month += 1; }
                return true;
            }
            for &(day, r) in &self.hit_cal_days {
                if r.contains(x, y) {
                    self.selected_day = day;
                    return true;
                }
            }
            let del_hit = self.hit_cal_ev_dels.iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| *i);
            if let Some(idx) = del_hit {
                if idx < self.events.len() {
                    self.events.remove(idx);
                    self.save_persisted();
                }
                return true;
            }
        }

        // 5. Tasks controls
        if self.widget_visible(WidgetId::Tasks) {
            for (ti, tr) in self.hit_task_tabs.iter().enumerate() {
                if tr.contains(x, y) {
                    self.task_filter = ti;
                    return true;
                }
            }
            if self.hit_task_submit.contains(x, y) {
                let s = std::mem::take(&mut self.task_input);
                self.add_task(s);
                return true;
            }
            let del_hit = self.hit_task_dels.iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| *i);
            if let Some(idx) = del_hit {
                if idx < self.tasks.len() {
                    self.tasks.remove(idx);
                    self.save_persisted();
                }
                return true;
            }
            let star_hit = self.hit_task_stars.iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| *i);
            if let Some(idx) = star_hit {
                if let Some(tk) = self.tasks.get_mut(idx) {
                    tk.star = !tk.star;
                    self.save_persisted();
                }
                return true;
            }
            let tog_hit = self.hit_task_toggles.iter().find(|(_, r)| r.contains(x, y)).map(|(i, _)| *i);
            if let Some(idx) = tog_hit {
                if let Some(tk) = self.tasks.get_mut(idx) {
                    tk.done = !tk.done;
                    self.save_persisted();
                }
                return true;
            }
        }

        // 6. Tools tabs & buttons
        if self.widget_visible(WidgetId::Tools) {
            for (ti, tr) in self.hit_tool_tabs.iter().enumerate() {
                if tr.contains(x, y) {
                    self.tools_tab = ti;
                    self.recompute_layout();
                    return true;
                }
            }
            if self.tools_tab == 0 {
                if self.cmd_has_apply && self.hit_cmd_apply.contains(x, y) {
                    self.apply_cmd_todo();
                    return true;
                }
                const HINTS: [&str; 4] = ["/todo ", "1920 / 16 * 9", "22 c to f", "10 km to mi"];
                for (i, hr) in self.hit_cmd_hints.iter().enumerate() {
                    if hr.contains(x, y) {
                        self.cmd_input = HINTS[i].into();
                        self.eval_cmd();
                        self.set_active_field(TextField::Cmd);
                        return true;
                    }
                }
            } else if self.tools_tab == 1 {
                if self.hit_note_to_task.contains(x, y) {
                    if let Some(line) = self.note_text.lines().map(|l| l.trim()).find(|l| !l.is_empty()) {
                        let s = line.to_string();
                        self.add_task(s);
                    }
                    return true;
                }
            } else if self.tools_tab == 2 {
                if self.hit_pomo_toggle.contains(x, y) {
                    self.pomo_running = !self.pomo_running;
                    return true;
                }
                if self.hit_pomo_reset.contains(x, y) {
                    self.pomo_running = false;
                    self.pomo_left_sec = if self.pomo_break { 5.0 * 60.0 } else { 25.0 * 60.0 };
                    return true;
                }
                if self.hit_pomo_mode.contains(x, y) {
                    self.pomo_running = false;
                    self.pomo_break = !self.pomo_break;
                    self.pomo_left_sec = if self.pomo_break { 5.0 * 60.0 } else { 25.0 * 60.0 };
                    return true;
                }
            }
        }

        // 7. Drag whichever visible widget card was clicked
        for (wid, r) in [
            (WidgetId::Tools, self.rect_tools),
            (WidgetId::Tasks, self.rect_tasks),
            (WidgetId::Calendar, self.rect_cal),
            (WidgetId::Media, self.rect_media),
            (WidgetId::Clock, self.rect_clock),
        ] {
            if self.widget_visible(wid) && r.contains(x, y) {
                self.drag = Some(DragInfo {
                    wid,
                    offset_x: x - r.x,
                    offset_y: y - r.y,
                });
                return true;
            }
        }
        false
    }

    fn seek_media_at(&mut self, x: f32) {
        if self.media.dur <= 0.0 || self.hit_media_wave.w <= 1.0 {
            return;
        }
        let frac = ((x - self.hit_media_wave.x) / self.hit_media_wave.w).clamp(0.0, 1.0);
        let pos = frac as f64 * self.media.dur;
        self.media.pos = pos;
        self.media.sync_at = Instant::now();
        self.outbox.push_back(
            serde_json::json!({ "t": "mediaCmd", "action": "seek", "pos": (pos * 10.0).round() / 10.0 })
                .to_string(),
        );
    }

    fn rect_mut(&mut self, w: WidgetId) -> &mut Rect {
        match w {
            WidgetId::Clock => &mut self.rect_clock,
            WidgetId::Media => &mut self.rect_media,
            WidgetId::Calendar => &mut self.rect_cal,
            WidgetId::Tasks => &mut self.rect_tasks,
            WidgetId::Tools => &mut self.rect_tools,
        }
    }
}
