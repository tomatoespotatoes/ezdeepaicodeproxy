//! The six screens.
//!
//! Every screen is a list or a form. Numbers are monospace and right-aligned so
//! columns line up and a changing digit does not shift anything, and the only
//! saturated colour is state.

use eframe::egui;
use egui::{Align, Color32, Id, Layout, RichText};

use crate::ui::model::Snapshot;
use crate::ui::theme;
use crate::ui::{format_age, format_int, App, Command, TierFilter};

/// A number that walks to its new value instead of jumping.
fn counted(ctx: &egui::Context, key: &str, value: i64) -> String {
    let animated = ctx.animate_value_with_time(Id::new(("count", key)), value as f32, 0.45);
    format_int(animated.round() as i64)
}

/// Requests bucketed over a window, oldest first.
fn volume(snapshot: &Snapshot, buckets: usize, span_secs: i64) -> Vec<f32> {
    let now = crate::store::now_secs();
    let mut out = vec![0.0_f32; buckets];
    for record in &snapshot.requests {
        let age = now - record.at;
        if age < 0 || age > span_secs {
            continue;
        }
        let index = buckets as i64 - 1 - (age * buckets as i64 / span_secs);
        if index >= 0 && (index as usize) < buckets {
            out[index as usize] += 1.0;
        }
    }
    out
}

fn tile(
    ui: &mut egui::Ui,
    key: &str,
    label: &str,
    value: String,
    sub: String,
    accent: Color32,
) {
    theme::card(ui, ("tile", key), |ui| {
        ui.set_min_width(196.0);
        ui.label(theme::caps(label));
        ui.add_space(theme::S2);
        ui.label(theme::metric(value).color(accent));
        ui.add_space(theme::S1);
        ui.label(theme::label(sub));
    });
}

pub fn overview(app: &mut App, ui: &mut egui::Ui, snap: &Snapshot) {
    let ctx = ui.ctx().clone();
    let average_ratio = if snap.ratios.is_empty() {
        1.0
    } else {
        snap.ratios.iter().map(|r| r.2).sum::<f64>() / snap.ratios.len() as f64
    };

    ui.horizontal_wrapped(|ui| {
        tile(
            ui,
            "requests",
            "Requests 24h",
            counted(&ctx, "requests", snap.stats.requests_24h),
            format!("{} all time", format_int(snap.stats.requests)),
            theme::TEXT,
        );
        tile(
            ui,
            "prompt",
            "Prompt tokens",
            counted(&ctx, "prompt", snap.stats.prompt_tokens),
            format!("{} generated", format_int(snap.stats.completion_tokens)),
            theme::TEXT,
        );
        tile(
            ui,
            "trimmed",
            "Context trimmed",
            counted(&ctx, "trimmed", snap.stats.trimmed),
            format!(
                "{} restored · {} cut",
                format_int(snap.stats.restored),
                format_int(snap.stats.truncated)
            ),
            if snap.stats.trimmed > 0 {
                theme::WARN
            } else {
                theme::TEXT
            },
        );
        tile(
            ui,
            "ratio",
            "Estimator ratio",
            format!("{average_ratio:.2}"),
            format!("{} model(s) calibrated", snap.ratios.len()),
            if (average_ratio - 1.0).abs() > 0.15 {
                theme::WARN
            } else {
                theme::OK
            },
        );
    });

    ui.add_space(theme::S3);

    // -- volume ------------------------------------------------------------
    let buckets = volume(snap, 24, 3_600);
    theme::card(ui, "volume", |ui| {
        ui.horizontal(|ui| {
            ui.label(theme::caps("Request volume · last hour"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let total: f32 = buckets.iter().sum();
                ui.label(theme::mono(format!("{}", total as i64), theme::TEXT));
                ui.label(theme::label("requests"));
            });
        });
        ui.add_space(theme::S2);
        let reveal = ctx.animate_value_with_time(Id::new("volume-reveal"), 1.0, 0.6);
        theme::sparkline(
            ui,
            &buckets,
            egui::vec2(ui.available_width(), 54.0),
            theme::ACCENT,
            reveal,
        );
        ui.add_space(theme::S1);
        ui.horizontal(|ui| {
            ui.label(theme::label("60 min ago"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(theme::label("now"));
            });
        });
    });

    ui.add_space(theme::S3);
    ui.columns(2, |columns| {
        // -- lane ---------------------------------------------------------
        theme::card(&mut columns[0], "lane", |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::caps("Lane"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Refresh catalog").clicked() {
                        app.send(Command::RefreshCatalog);
                    }
                });
            });
            ui.add_space(theme::S3);
            theme::kv(ui, "Origin", theme::mono(snap.origin.clone(), theme::TEXT));
            theme::kv(ui, "Lane version", theme::mono(snap.lane_version.clone(), theme::TEXT));
            theme::kv(
                ui,
                "Machine",
                if snap.machine_known {
                    theme::body("fingerprint known")
                } else {
                    RichText::new("not derived").color(theme::WARN)
                },
            );
            theme::kv(
                ui,
                "Catalog",
                theme::body(format!("{} models · {} free", snap.catalog_models, snap.catalog_free)),
            );
            theme::kv(ui, "Fetched", theme::body(format_age(snap.catalog_age)));

            if let Some(error) = &snap.catalog_error {
                ui.add_space(theme::S2);
                ui.label(RichText::new(error).color(theme::DANGER).size(theme::LABEL));
            }

            ui.add_space(theme::S3);
            theme::hairline(ui);
            ui.add_space(theme::S2);
            ui.label(theme::label(format!(
                "Trimming to {} tokens. The catalog advertises up to 320 000; the lane delivers about 43 500 before it silently drops the front of the prompt.",
                snap.context_cap
            )));
        });

        // -- accounts -----------------------------------------------------
        theme::card(&mut columns[1], "accounts", |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::caps("Accounts"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Manage").clicked() {
                        app.tab = crate::ui::Tab::Keys;
                    }
                });
            });
            ui.add_space(theme::S3);

            if snap.keys.is_empty() {
                if theme::empty_state(
                    ui,
                    "No credential yet",
                    "The gateway cannot reach the lane without one.",
                    Some("Add a key"),
                ) {
                    app.tab = crate::ui::Tab::Keys;
                }
                return;
            }

            for row in &snap.keys {
                theme::nested_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::live_dot(
                            ui,
                            row.key.state == "ok",
                            theme::state_color(&row.key.state),
                        );
                        ui.label(theme::body(&row.key.label).strong());
                        theme::pill(ui, &row.key.state, theme::state_color(&row.key.state));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Verify").clicked() {
                                app.send(Command::VerifyKey(row.key.label.clone()));
                            }
                            let balance = row
                                .key
                                .balance
                                .clone()
                                .unwrap_or_else(|| "-".into());
                            ui.label(theme::mono(balance, theme::ACCENT));
                            ui.label(theme::caps("theos"));
                        });
                    });
                    ui.add_space(theme::S1);
                    ui.horizontal(|ui| {
                        ui.label(theme::mono_small(row.key.mask.clone(), theme::TEXT_MUTED));
                        ui.add_space(theme::S3);
                        ui.label(theme::label(format!(
                            "ok {} · fail {}",
                            row.key.ok_count, row.key.fail_count
                        )));
                    });
                });
                ui.add_space(theme::S2);
            }
        });
    });

    ui.add_space(theme::S3);
    ui.columns(2, |columns| {
        // -- live ---------------------------------------------------------
        let live: Vec<_> = app
            .events
            .lock()
            .unwrap()
            .iter()
            .take(5)
            .cloned()
            .collect();
        theme::card(&mut columns[0], "live", |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::caps("Live"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    theme::live_dot(ui, true, theme::OK);
                });
            });
            ui.add_space(theme::S3);
            if live.is_empty() {
                ui.label(theme::dim("Waiting for the first event."));
            }
            for event in &live {
                ui.horizontal(|ui| {
                    ui.label(theme::mono_small(event.kind.clone(), theme::ACCENT));
                    ui.add_space(theme::S2);
                    ui.label(theme::label(describe_event(&event.payload)));
                });
                ui.add_space(theme::S1);
            }
        });

        // -- guard --------------------------------------------------------
        theme::card(&mut columns[1], "guard", |ui| {
            ui.label(theme::caps("Guard"));
            ui.add_space(theme::S3);
            theme::kv(
                ui,
                "Advertised context",
                theme::mono(format!("{}", snap.context_cap), theme::TEXT),
            );
            theme::kv(
                ui,
                "Advertised output",
                theme::mono(format!("{}", snap.output_cap), theme::TEXT),
            );
            theme::kv(
                ui,
                "Estimator",
                theme::mono(
                    if snap.estimator_bpe { "bpe:cl100k" } else { "heuristic" }.to_string(),
                    theme::TEXT,
                ),
            );
            theme::kv(
                ui,
                "Calibration",
                if snap.calibrate {
                    theme::body("from provider usage")
                } else {
                    RichText::new("off").color(theme::WARN)
                },
            );
            theme::kv(
                ui,
                "Memory",
                theme::body(format!(
                    "{} turns · {} sessions",
                    snap.memory_turns, snap.memory_sessions
                )),
            );
            theme::kv(
                ui,
                "Transcripts",
                theme::mono(
                    format!("{}", snap.stats.conversations),
                    theme::TEXT,
                ),
            );
            ui.add_space(theme::S3);
            ui.horizontal(|ui| {
                if ui.button("Settings").clicked() {
                    app.tab = crate::ui::Tab::Settings;
                }
                if ui.button("Inspect traffic").clicked() {
                    app.tab = crate::ui::Tab::Traffic;
                }
            });
        });
    });

    ui.add_space(theme::S3);
    theme::card(ui, "recent", |ui| {
        ui.horizontal(|ui| {
            ui.label(theme::caps("Recent traffic"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("All requests").clicked() {
                    app.tab = crate::ui::Tab::Traffic;
                }
            });
        });
        ui.add_space(theme::S3);
        if snap.requests.is_empty() {
            ui.label(theme::dim(
                "Nothing yet. Point a client at /v1 and rows appear as requests land.",
            ));
            return;
        }
        egui::Grid::new("recent-grid")
            .num_columns(5)
            .spacing([theme::S4, theme::S2])
            .show(ui, |ui| {
                for header in ["Status", "Model", "Prompt → actual", "Guard", "Time"] {
                    ui.label(theme::caps(header));
                }
                ui.end_row();

                for record in snap.requests.iter().take(6) {
                    theme::pill(ui, &record.status.to_string(), theme::status_color(record.status));
                    ui.label(theme::body(
                        record.model.clone().unwrap_or_else(|| "-".into()),
                    ));
                    ui.label(theme::mono(
                        format!(
                            "{} → {}",
                            format_int(record.est_tokens),
                            record
                                .prompt_tokens
                                .map(format_int)
                                .unwrap_or_else(|| "?".into())
                        ),
                        theme::TEXT,
                    ));
                    ui.label(theme::mono_small(guard_text(record), guard_color(record)));
                    theme::number_cell(ui, format!("{} ms", record.upstream_ms), theme::TEXT_MUTED);
                    ui.end_row();
                }
            });
    });
}

fn guard_text(record: &crate::store::RequestRecord) -> String {
    let mut parts = Vec::new();
    if record.restored > 0 {
        parts.push(format!("+{}", record.restored));
    }
    if record.trimmed > 0 {
        parts.push(format!("-{}", record.trimmed));
    }
    if record.truncated > 0 {
        parts.push("cut".into());
    }
    if parts.is_empty() {
        "clean".into()
    } else {
        parts.join(" ")
    }
}

fn guard_color(record: &crate::store::RequestRecord) -> Color32 {
    if record.truncated > 0 || record.trimmed > 0 {
        theme::WARN
    } else if record.restored > 0 {
        theme::ACCENT
    } else {
        theme::TEXT_MUTED
    }
}

pub fn models(app: &mut App, ui: &mut egui::Ui, snap: &Snapshot) {
    ui.horizontal(|ui| {
        ui.label(theme::caps(format!(
            "{} of {} enabled",
            snap.models.iter().filter(|m| m.enabled).count(),
            snap.models.len()
        )));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Disable all theos").clicked() {
                app.send(Command::SetTier {
                    free: false,
                    enabled: false,
                });
            }
            if ui.button("Enable all free").clicked() {
                app.send(Command::SetTier {
                    free: true,
                    enabled: true,
                });
            }
        });
    });
    ui.add_space(theme::S3);

    theme::card(ui, "models-toolbar", |ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.search)
                    .hint_text("filter by id")
                    .desired_width(240.0),
            );
            ui.add_space(theme::S2);
            for (filter, title) in [
                (TierFilter::All, "All"),
                (TierFilter::Free, "Free"),
                (TierFilter::Paid, "Theos"),
            ] {
                let selected = app.tier_filter == filter;
                let heat = ui.ctx().animate_bool_with_time(
                    Id::new(("tier", title)),
                    selected,
                    theme::MED,
                );
                let button = egui::Button::new(
                    RichText::new(title)
                        .size(theme::BODY)
                        .color(theme::mix(theme::TEXT_DIM, theme::TEXT, heat)),
                )
                .fill(theme::mix(theme::PANEL_HI, theme::ACCENT_SOFT, heat))
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    theme::mix(theme::BORDER, theme::ACCENT, heat * 0.8),
                ));
                if ui.add(button).clicked() {
                    app.tier_filter = filter;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(theme::label(
                    "A disabled model is unreachable, even by name.",
                ));
            });
        });
    });

    ui.add_space(theme::S2);

    let needle = app.search.to_lowercase();
    let rows: Vec<_> = snap
        .models
        .iter()
        .filter(|row| needle.is_empty() || row.id.to_lowercase().contains(&needle))
        .filter(|row| match app.tier_filter {
            TierFilter::Free => row.free,
            TierFilter::Paid => !row.free,
            TierFilter::All => true,
        })
        .collect();

    if rows.is_empty() {
        theme::card(ui, "models-empty", |ui| {
            ui.label(theme::dim("No model matches this filter."));
        });
        return;
    }

    theme::card(ui, "models-table", |ui| {
        egui::Grid::new("models-grid")
            .num_columns(7)
            .spacing([theme::S4, theme::S2])
            .show(ui, |ui| {
                for header in ["", "Model", "Tier", "Context claimed → served", "Output", "Notes", ""] {
                    ui.label(theme::caps(header));
                }
                ui.end_row();

                for row in &rows {
                    let mut enabled = row.enabled;
                    if ui.checkbox(&mut enabled, "").changed() {
                        app.send(Command::SetModel {
                            id: row.id.clone(),
                            enabled: Some(enabled),
                        });
                    }
                    let heat = ui
                        .ctx()
                        .animate_bool_with_time(Id::new(("model", &row.id)), row.enabled, theme::FAST);
                    ui.label(theme::mono(
                        row.id.clone(),
                        theme::mix(theme::TEXT_MUTED, theme::TEXT, heat),
                    ));
                    if row.free {
                        theme::pill(ui, "free", theme::OK);
                    } else {
                        theme::pill(ui, "theos", theme::WARN);
                    }
                    theme::number_cell(
                        ui,
                        format!(
                            "{} → {}",
                            format_int(row.claimed_context.unwrap_or(0)),
                            format_int(row.delivered_context.unwrap_or(0))
                        ),
                        theme::TEXT_DIM,
                    );
                    theme::number_cell(
                        ui,
                        format!(
                            "{} → {}",
                            format_int(row.claimed_output.unwrap_or(0)),
                            format_int(row.delivered_output.unwrap_or(0))
                        ),
                        theme::TEXT_DIM,
                    );
                    if row.reasoning {
                        theme::pill(ui, "reasoning", theme::ACCENT);
                    } else {
                        ui.label("");
                    }
                    if row.explicit.is_some() {
                        if ui.small_button("reset").clicked() {
                            app.send(Command::SetModel {
                                id: row.id.clone(),
                                enabled: None,
                            });
                        }
                    } else {
                        ui.label("");
                    }
                    ui.add_space(theme::S1);
                    ui.end_row();
                }
            });
    });
}

pub fn keys(app: &mut App, ui: &mut egui::Ui, snap: &Snapshot) {
    ui.label(theme::caps("Credentials"));
    ui.add_space(theme::S1);
    ui.label(theme::label(
        "Quota is account-scoped: a second key on the same account does not clear a daily cap. Failover walks this list in order.",
    ));
    ui.add_space(theme::S3);

    if snap.keys.is_empty() {
        theme::card(ui, "keys-empty", |ui| {
            ui.label(theme::dim("No key stored yet."));
        });
        ui.add_space(theme::S3);
    }

    for row in &snap.keys {
        theme::card(ui, ("key", &row.key.label), |ui| {
            ui.horizontal(|ui| {
                theme::live_dot(
                    ui,
                    row.key.state == "ok",
                    theme::state_color(&row.key.state),
                );
                ui.label(theme::body(&row.key.label).strong());
                theme::pill(ui, &row.key.state, theme::state_color(&row.key.state));
                if row.key.is_pro {
                    theme::pill(ui, "pro", theme::ACCENT);
                }
                if row.key.cooling_down() {
                    theme::pill(ui, "cooling down", theme::WARN);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Remove").clicked() {
                        app.send(Command::DeleteKey(row.key.label.clone()));
                    }
                    if ui.button("Verify").clicked() {
                        app.send(Command::VerifyKey(row.key.label.clone()));
                    }
                });
            });

            ui.add_space(theme::S3);
            ui.columns(3, |columns| {
                columns[0].vertical(|ui| {
                    ui.label(theme::caps("Api-Key"));
                    ui.add_space(theme::S1);
                    ui.label(theme::mono(row.key.mask.clone(), theme::TEXT_DIM));
                });
                columns[1].vertical(|ui| {
                    ui.label(theme::caps("Theos balance"));
                    ui.add_space(theme::S1);
                    ui.label(
                        RichText::new(
                            row.key
                                .balance
                                .clone()
                                .unwrap_or_else(|| "-".into()),
                        )
                        .size(18.0)
                        .family(egui::FontFamily::Monospace)
                        .color(theme::ACCENT),
                    );
                });
                columns[2].vertical(|ui| {
                    ui.label(theme::caps("Account"));
                    ui.add_space(theme::S1);
                    ui.label(theme::body(
                        row.key
                            .username
                            .clone()
                            .unwrap_or_else(|| "-".into()),
                    ));
                });
            });

            if let Some(error) = &row.key.last_error {
                ui.add_space(theme::S2);
                ui.label(RichText::new(error).size(theme::LABEL).color(theme::DANGER));
            }
        });
        ui.add_space(theme::S3);
    }

    theme::card(ui, "keys-add", |ui| {
        ui.label(theme::caps("Add a key"));
        ui.add_space(theme::S3);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.form.key_label)
                    .hint_text("label · work")
                    .desired_width(170.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut app.form.key_value)
                    .hint_text("paste the Api-Key")
                    .password(true)
                    .desired_width(400.0),
            );
            if ui.button("Verify and store").clicked() {
                if app.form.key_value.trim().is_empty() {
                    app.notify("Paste a key first", true);
                } else {
                    app.send(Command::AddKey {
                        label: if app.form.key_label.trim().is_empty() {
                            "default".into()
                        } else {
                            app.form.key_label.trim().to_string()
                        },
                        api_key: app.form.key_value.clone(),
                    });
                    app.form.key_value.clear();
                }
            }
        });
        ui.add_space(theme::S2);
        ui.label(theme::label(
            "Checked against /theos before it is stored. The key goes into the local SQLite store and is never echoed back; this panel only ever shows a mask.",
        ));
    });
}

pub fn traffic(app: &mut App, ui: &mut egui::Ui, snap: &Snapshot) {
    ui.horizontal(|ui| {
        ui.label(theme::caps(format!(
            "{} requests · {} errors",
            format_int(snap.stats.requests),
            format_int(snap.stats.errors)
        )));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(theme::label(format!(
                "retention {} rows",
                app.state.cfg.store.request_retention
            )));
        });
    });
    ui.add_space(theme::S3);

    if snap.requests.is_empty() {
        theme::card(ui, "traffic-empty", |ui| {
            if theme::empty_state(
                ui,
                "No requests yet",
                "Point an OpenAI or Anthropic client at this gateway and traffic appears here.",
                None,
            ) {}
        });
        return;
    }

    theme::card(ui, "traffic-table", |ui| {
        egui::ScrollArea::horizontal().show(ui, |ui| {
            egui::Grid::new("traffic-grid")
                .num_columns(9)
                .spacing([theme::S3, theme::S2])
                .show(ui, |ui| {
                    for header in [
                        "Status", "Route", "Model", "Key", "Est → actual", "Out", "Guard", "Latency",
                        "Client",
                    ] {
                        ui.label(theme::caps(header));
                    }
                    ui.end_row();

                    for record in &snap.requests {
                        theme::pill(
                            ui,
                            &record.status.to_string(),
                            theme::status_color(record.status),
                        );
                        ui.label(theme::mono_small(record.route.clone(), theme::TEXT_DIM));
                        ui.label(theme::body(
                            record.model.clone().unwrap_or_else(|| "-".into()),
                        ));
                        ui.label(theme::mono_small(
                            record.key_label.clone().unwrap_or_else(|| "-".into()),
                            theme::TEXT_DIM,
                        ));
                        ui.label(theme::mono(
                            format!(
                                "{} → {}",
                                format_int(record.est_tokens),
                                record
                                    .prompt_tokens
                                    .map(format_int)
                                    .unwrap_or_else(|| "?".into())
                            ),
                            theme::TEXT,
                        ));
                        theme::number_cell(
                            ui,
                            record
                                .completion_tokens
                                .map(format_int)
                                .unwrap_or_else(|| "-".into()),
                            theme::TEXT_DIM,
                        );
                        ui.label(theme::mono_small(guard_text(record), guard_color(record)));
                        theme::number_cell(
                            ui,
                            format!("{} ms", record.upstream_ms),
                            theme::TEXT_DIM,
                        );
                        ui.label(theme::label(
                            record
                                .client
                                .clone()
                                .unwrap_or_else(|| "-".into()),
                        ));
                        ui.end_row();
                    }
                });
        });
    });
}

pub fn sessions(app: &mut App, ui: &mut egui::Ui, snap: &Snapshot) {
    ui.horizontal(|ui| {
        ui.label(theme::caps(format!(
            "{} transcripts · {} turns stored",
            format_int(snap.stats.conversations),
            format_int(snap.stats.stored_messages)
        )));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Clear all").clicked() {
                app.send(Command::ClearConversations);
            }
        });
    });
    ui.add_space(theme::S1);
    ui.label(theme::label(
        "What the gateway replays when a client sends only a tail. On disk, so a restart does not forget.",
    ));
    ui.add_space(theme::S3);

    if snap.conversations.is_empty() {
        theme::card(ui, "sessions-empty", |ui| {
            theme::empty_state(
                ui,
                "Nothing stored",
                "The first request with a conversation id creates a transcript here.",
                None,
            );
        });
        return;
    }

    ui.columns(2, |columns| {
        egui::ScrollArea::vertical()
            .id_salt("conversations")
            .max_height(620.0)
            .show(&mut columns[0], |ui| {
                for summary in &snap.conversations {
                    let selected = app
                        .selected_conversation
                        .as_deref()
                        .map(|id| id == summary.id)
                        .unwrap_or(false);
                    let heat = ui.ctx().animate_bool_with_time(
                        Id::new(("conv", &summary.id)),
                        selected,
                        theme::FAST,
                    );
                    egui::Frame::new()
                        .fill(theme::mix(theme::PANEL_HI, theme::ACCENT_SOFT, heat))
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            theme::mix(theme::BORDER, theme::ACCENT, heat * 0.7),
                        ))
                        .corner_radius(egui::CornerRadius::same(9))
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let label = if summary.id.len() > 20 {
                                    format!("{}…", &summary.id[..20])
                                } else {
                                    summary.id.clone()
                                };
                                ui.label(theme::mono_small(label, theme::TEXT));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("×").clicked() {
                                        app.send(Command::DeleteConversation(
                                            summary.id.clone(),
                                        ));
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.label(theme::label(
                                    summary.model.clone().unwrap_or_else(|| "-".into()),
                                ));
                                ui.add_space(theme::S2);
                                ui.label(theme::mono_small(
                                    format!("{} turns", summary.turns),
                                    theme::TEXT_DIM,
                                ));
                                ui.label(theme::mono_small(
                                    format!("~{} tok", format_int(summary.est_tokens)),
                                    theme::TEXT_DIM,
                                ));
                            });
                            if ui
                                .add(egui::Button::new(theme::label("inspect")).frame(false))
                                .clicked()
                            {
                                app.selected_conversation = Some(summary.id.clone());
                                app.send(Command::LoadConversation(summary.id.clone()));
                            }
                        });
                    ui.add_space(theme::S2);
                }
            });

        theme::card(&mut columns[1], "turns", |ui| {
            match &app.selected_conversation {
                None => {
                    ui.label(theme::dim(
                        "Pick a conversation to see exactly which turns would be replayed.",
                    ));
                }
                Some(id) => {
                    ui.label(theme::caps("Replay for"));
                    ui.label(theme::mono_small(id.clone(), theme::TEXT_DIM));
                    ui.add_space(theme::S3);
                    let turns = app.turns.lock().unwrap().clone();
                    if turns.is_empty() {
                        ui.label(theme::dim("No turns stored for this conversation."));
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("turns")
                        .max_height(540.0)
                        .show(ui, |ui| {
                            for turn in &turns {
                                theme::nested_frame().show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(theme::mono_small(
                                            format!("#{:02}", turn.seq),
                                            theme::TEXT_MUTED,
                                        ));
                                        ui.label(theme::body(&turn.role).strong());
                                        if turn.tool_calls {
                                            theme::pill(ui, "tool call", theme::ACCENT);
                                        }
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(theme::mono_small(
                                                    format!("{} tok", turn.tokens),
                                                    theme::TEXT_DIM,
                                                ));
                                            },
                                        );
                                    });
                                    if !turn.preview.is_empty() {
                                        ui.label(theme::label(turn.preview.clone()));
                                    }
                                });
                                ui.add_space(theme::S1);
                            }
                        });
                }
            }
        });
    });
}

pub fn settings(app: &mut App, ui: &mut egui::Ui, snap: &Snapshot) {
    ui.columns(2, |columns| {
        // -- listener -----------------------------------------------------
        theme::card(&mut columns[0], "settings-listen", |ui| {
            ui.label(theme::caps("Listening address"));
            ui.add_space(theme::S3);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.form.host)
                        .hint_text("host")
                        .desired_width(150.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.form.port)
                        .hint_text("port")
                        .desired_width(80.0),
                );
                if ui.button("Apply").clicked() {
                    match (
                        app.form.host.trim().to_string(),
                        app.form.port.trim().parse::<u16>(),
                    ) {
                        (host, Ok(port)) if !host.is_empty() && port > 0 => {
                            app.send(Command::MoveServer { host, port });
                        }
                        _ => app.notify("Host must be non-empty and port 1-65535", true),
                    }
                }
            });
            ui.add_space(theme::S2);
            ui.label(theme::label(format!(
                "Config says {}; live socket is {}. A change is refused if the port is taken, so the gateway is never left down.",
                snap.binds_to,
                snap.addr
                    .map(|addr| addr.to_string())
                    .unwrap_or_else(|| "not listening".into())
            )));
            if snap.gateway_token_set {
                ui.add_space(theme::S2);
                theme::pill(ui, "gateway token required", theme::WARN);
            }
        });

        // -- guard --------------------------------------------------------
        theme::card(&mut columns[1], "settings-guard", |ui| {
            ui.label(theme::caps("Context guard"));
            ui.add_space(theme::S3);
            egui::Grid::new("guard-grid")
                .num_columns(2)
                .spacing([theme::S3, theme::S2])
                .show(ui, |ui| {
                    ui.label(theme::dim("Context cap"));
                    ui.add(egui::TextEdit::singleline(&mut app.form.context_cap).desired_width(100.0));
                    ui.end_row();
                    ui.label(theme::dim("Output cap"));
                    ui.add(egui::TextEdit::singleline(&mut app.form.output_cap).desired_width(100.0));
                    ui.end_row();
                    ui.label(theme::dim("Memory turns"));
                    ui.add(egui::TextEdit::singleline(&mut app.form.memory_turns).desired_width(100.0));
                    ui.end_row();
                    ui.label(theme::dim("Memory sessions"));
                    ui.add(egui::TextEdit::singleline(&mut app.form.memory_sessions).desired_width(100.0));
                    ui.end_row();
                });
            ui.add_space(theme::S3);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    app.send(Command::PatchSettings {
                        context_cap: app.form.context_cap.trim().parse::<u32>().ok(),
                        output_cap: app.form.output_cap.trim().parse::<u32>().ok(),
                        memory_turns: app.form.memory_turns.trim().parse::<u32>().ok(),
                        memory_sessions: app.form.memory_sessions.trim().parse::<u32>().ok(),
                    });
                }
                ui.label(theme::label(format!(
                    "file: {} / {}",
                    snap.config_context_cap, snap.config_output_cap
                )));
            });
            ui.add_space(theme::S2);
            ui.label(theme::label(
                "0 disables the guard. A runtime change is persisted and outlives a restart.",
            ));
        });
    });

    ui.add_space(theme::S3);
    ui.columns(2, |columns| {
        theme::card(&mut columns[0], "settings-background", |ui| {
            ui.label(theme::caps("Background"));
            ui.add_space(theme::S3);
            let mut autostart = app.form.autostart;
            if ui
                .checkbox(&mut autostart, "Start with Windows")
                .changed()
            {
                match crate::autostart::set(autostart) {
                    Ok(()) => {
                        app.form.autostart = autostart;
                        app.notify(
                            if autostart {
                                "Autostart enabled"
                            } else {
                                "Autostart disabled"
                            },
                            false,
                        );
                    }
                    Err(err) => app.notify(format!("Could not change autostart: {err}"), true),
                }
            }
            let mut minimized = app.form.start_minimized;
            if ui
                .checkbox(&mut minimized, "Start minimised")
                .changed()
            {
                app.form.start_minimized = minimized;
                crate::autostart::set_start_minimized(&app.state, minimized);
                app.notify("Saved", false);
            }
            ui.add_space(theme::S2);
            ui.label(theme::label(
                "Closing the window minimises it; the gateway keeps answering. Use the tray icon to reopen or quit.",
            ));
        });

        theme::card(&mut columns[1], "settings-data", |ui| {
            ui.label(theme::caps("Data & control"));
            ui.add_space(theme::S3);
            ui.label(theme::mono_small(snap.data_path.clone(), theme::TEXT_DIM));
            ui.add_space(theme::S3);
            ui.horizontal(|ui| {
                if ui.button("Open folder").clicked() {
                    if let Some(parent) = std::path::Path::new(&snap.data_path).parent() {
                        #[cfg(windows)]
                        {
                            let _ = std::process::Command::new("explorer")
                                .arg(parent)
                                .spawn();
                        }
                    }
                }
                if ui.button("Quit deeplane").clicked() {
                    app.quitting = true;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.add_space(theme::S3);
            theme::hairline(ui);
            ui.add_space(theme::S2);
            ui.label(theme::label(format!(
                "deeplane {} · {} · up {}",
                crate::VERSION,
                snap.origin,
                crate::ui::format_secs(app.state.started.elapsed().as_secs())
            )));
        });
    });
}

/// One line of an event payload, whichever shape it has.
fn describe_event(payload: &serde_json::Value) -> String {
    if let Some(status) = payload.get("status").and_then(|v| v.as_i64()) {
        let route = payload
            .get("route")
            .and_then(|v| v.as_str())
            .unwrap_or("request");
        let model = payload.get("model").and_then(|v| v.as_str()).unwrap_or("-");
        let est = payload.get("est_tokens").and_then(|v| v.as_i64()).unwrap_or(0);
        let actual = payload
            .get("prompt_tokens")
            .and_then(|v| v.as_i64())
            .map(|v| v.to_string())
            .unwrap_or_else(|| "?".into());
        return format!("{status} · {route} · {model} · {est}→{actual} tokens");
    }
    if let Some(id) = payload.get("id").and_then(|v| v.as_str()) {
        let enabled = payload
            .get("enabled")
            .and_then(|v| v.as_bool())
            .map(|v| if v { "enabled" } else { "disabled" })
            .unwrap_or("reset");
        return format!("{id} {enabled}");
    }
    if let Some(label) = payload.get("label").and_then(|v| v.as_str()) {
        let state = payload
            .get("state")
            .and_then(|v| v.as_str())
            .unwrap_or("changed");
        let balance = payload
            .get("balance")
            .and_then(|v| v.as_str())
            .map(|v| format!(" · {v} theos"))
            .unwrap_or_default();
        return format!("key {label}: {state}{balance}");
    }
    if let Some(models) = payload.get("models").and_then(|v| v.as_i64()) {
        let free = payload.get("free").and_then(|v| v.as_i64()).unwrap_or(0);
        return format!("catalog refreshed · {models} models · {free} free");
    }
    payload.to_string().chars().take(120).collect()
}
