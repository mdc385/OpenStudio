// ====================================================================================================
// Colisiumos on the phone — import existing NSFW character collections from the internet
// (Danbooru public gallery, explicit, full-resolution originals, comics/manga skipped, adults only)
// and keep them offline in the app's private storage.
// ====================================================================================================

const COL_CHARS: [(&str, &str, &str); 2] = [
    ("android_18", "Android 18", "Dragon Ball"),
    ("chun_li", "Chun-Li", "Street Fighter"),
];
const COL_COUNTS: [u32; 3] = [8, 12, 20];

#[derive(Clone, Default)]
struct ColJobM {
    running: bool,
    #[allow(dead_code)]
    char_idx: usize,
    done: u32,
    total: u32,
    stage: String,
    err: Option<String>,
    note: String,
}

#[derive(Clone)]
struct ColItemM {
    path: PathBuf,
    w: u32,
    h: u32,
    #[allow(dead_code)]
    mtime: u64,
}

fn col_dir_m(slug: &str) -> PathBuf {
    let d = data_dir().join("colisiumos").join(slug);
    let _ = std::fs::create_dir_all(&d);
    d
}

fn col_is_image_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif")
}

fn col_count_m(slug: &str) -> usize {
    let mut n = 0usize;
    if let Ok(rd) = std::fs::read_dir(data_dir().join("colisiumos").join(slug)) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if col_is_image_ext(&ext) {
                n += 1;
            }
        }
    }
    n
}

fn scan_col_m(slug: &str) -> Vec<ColItemM> {
    let dir = data_dir().join("colisiumos").join(slug);
    let mut out: Vec<(u64, String, ColItemM)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if !col_is_image_ext(&ext) {
                continue;
            }
            let (w, h) = image::image_dimensions(&p).unwrap_or((832, 1216));
            let mtime = file_mtime_ms(&p);
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            out.push((mtime, name.clone(), ColItemM { path: p, w: w.max(1), h: h.max(1), mtime }));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    out.into_iter().map(|(_, _, i)| i).collect()
}

impl MobileApp {
    /// Open the Colisiumos section (closes Library / viewers / sheets and loads the saved pictures).
    fn open_colisiumos(&mut self, _ctx: &egui::Context) {
        self.library_open = false;
        self.lib_viewer = None;
        self.lib_delete_confirm = None;
        self.col_open = true;
        self.col_viewer = None;
        self.col_del_confirm = false;
        self.sidebar_open = false;
        self.chat_menu = None;
        self.chat_menu_confirm = false;
        self.sheet = SheetKind::None;
        self.viewer = None;
        self.close_ime();
        self.refresh_col_async();
    }

    /// Scan the saved pictures of the selected character on a worker thread (never on the UI thread).
    fn refresh_col_async(&mut self) {
        self.col_ready = false;
        let slug = COL_CHARS[self.col_char.min(COL_CHARS.len() - 1)].0.to_string();
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        thread::spawn(move || {
            let items = scan_col_m(&slug);
            let _ = tx.send(Ev::ColItems { slug, items });
            ctx.request_repaint();
        });
    }

    /// Start importing NSFW pictures for the selected character from the internet gallery.
    fn start_col_import(&mut self, ctx: &egui::Context) {
        let char_idx = self.col_char.min(COL_CHARS.len() - 1);
        let count = self.col_count.clamp(1, 20);
        let job = self.col_job.clone();
        if job.lock().map(|j| j.running).unwrap_or(false) {
            return;
        }
        if let Ok(mut j) = job.lock() {
            *j = ColJobM {
                running: true,
                char_idx,
                done: 0,
                total: count,
                stage: if is_ar() { "جارٍ البحث في المعرض…".into() } else { "searching the gallery…".into() },
                err: None,
                note: String::new(),
            };
        }
        self.col_cancel.store(false, Ordering::SeqCst);
        self.col_viewer = None;
        self.col_del_confirm = false;
        let cancel = self.col_cancel.clone();
        let tx = self.tx.clone();
        let ctx2 = ctx.clone();
        ctx.request_repaint();
        thread::spawn(move || {
            let slug = COL_CHARS[char_idx].0;
            let name = COL_CHARS[char_idx].1;
            let dir = col_dir_m(slug);
            let tag = if slug == "chun_li" { "chun-li" } else { "android_18" };
            let ua = "OpenStudio/1.9 (local personal app)";
            let agent = ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(15))
                .timeout(Duration::from_secs(45))
                .build();
            let mut err: Option<String> = None;
            let mut made = 0u32;
            let mut skipped = 0u32;
            let url = format!("https://danbooru.donmai.us/posts.json?tags={tag}+rating%3Aexplicit&limit=200");
            let mut posts: Vec<serde_json::Value> = Vec::new();
            match agent.get(&url).set("User-Agent", ua).call() {
                Ok(r) => match r.into_json::<serde_json::Value>() {
                    Ok(serde_json::Value::Array(arr)) => posts = arr,
                    _ => err = Some(msg("the gallery returned an unexpected answer", "أعاد المعرض ردًا غير متوقع")),
                },
                Err(ureq::Error::Status(code, _)) => {
                    err = Some(if is_ar() {
                        format!("رفض المعرض الطلب (HTTP {code}) — حاول لاحقًا")
                    } else {
                        format!("the gallery refused the request (HTTP {code}) — try again later")
                    });
                }
                Err(e) => {
                    err = Some(if is_ar() {
                        format!("فشل الاتصال بالإنترنت: {e}")
                    } else {
                        format!("internet request failed: {e}")
                    });
                }
            }
            // quality + adult-only filter (same rules as the Windows app)
            const BANNED: [&str; 12] = [
                "loli", "shota", "child", "young", "underage", "toddler", "infant", "baby", "aged_down", "middle_school", "elementary_school", "kindergarten",
            ];
            const QUALITY_SKIP: [&str; 8] = ["animated", "comic", "manga", "monochrome", "greyscale", "sketch", "chibi", "lowres"];
            posts.retain(|p| {
                let tags = p.get("tag_string").and_then(|x| x.as_str()).unwrap_or("");
                let w = p.get("image_width").and_then(|x| x.as_u64()).unwrap_or(0);
                let sz = p.get("file_size").and_then(|x| x.as_u64()).unwrap_or(0);
                let ext = p.get("file_ext").and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase();
                let toks: Vec<&str> = tags.split_whitespace().collect();
                col_is_image_ext(&ext)
                    && w >= 1000
                    && sz >= 250_000
                    && !toks.iter().any(|t| QUALITY_SKIP.contains(t))
                    && !toks.iter().any(|t| BANNED.contains(t))
            });
            posts.sort_by_key(|p| std::cmp::Reverse(p.get("score").and_then(|x| x.as_i64()).unwrap_or(0)));
            for post in &posts {
                if cancel.load(Ordering::SeqCst) || made >= count {
                    break;
                }
                let id = post.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                if id == 0 {
                    continue;
                }
                let ext = post.get("file_ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_ascii_lowercase();
                if !col_is_image_ext(&ext) {
                    skipped += 1;
                    continue;
                }
                let file_url = post
                    .get("file_url")
                    .and_then(|x| x.as_str())
                    .filter(|u| !u.is_empty())
                    .or_else(|| post.get("large_file_url").and_then(|x| x.as_str()))
                    .unwrap_or("");
                if file_url.is_empty() {
                    skipped += 1;
                    continue;
                }
                let dest = dir.join(format!("web_{id}.{ext}"));
                if dest.is_file() {
                    skipped += 1;
                    continue;
                }
                if let Ok(mut j) = job.lock() {
                    j.stage = if is_ar() {
                        format!("{name} · تنزيل {}/{}…", made + 1, count)
                    } else {
                        format!("{name} · downloading {}/{}…", made + 1, count)
                    };
                }
                ctx2.request_repaint();
                match agent.get(file_url).set("User-Agent", ua).call() {
                    Ok(r) => {
                        let mut bytes: Vec<u8> = Vec::new();
                        let mut rd = r.into_reader().take(48 * 1024 * 1024);
                        if rd.read_to_end(&mut bytes).is_ok() && bytes.len() > 4000 && std::fs::write(&dest, &bytes).is_ok() {
                            made += 1;
                            if let Ok(mut j) = job.lock() {
                                j.done = made;
                            }
                        } else {
                            skipped += 1;
                        }
                    }
                    Err(_) => skipped += 1,
                }
                ctx2.request_repaint();
                thread::sleep(Duration::from_millis(300));
            }
            let stopped = cancel.load(Ordering::SeqCst);
            if err.is_none() && made == 0 && !stopped {
                err = Some(msg(
                    "no new pictures could be imported (already imported, gallery empty or blocked)",
                    "لم يتم استيراد صور جديدة (تم استيرادها بالفعل أو المعرض فارغ أو محجوب)",
                ));
            }
            if let Ok(mut j) = job.lock() {
                j.running = false;
                j.note = if is_ar() {
                    format!("تم استيراد: {made} (تم تخطي {skipped})")
                } else {
                    format!("imported: {made} (skipped {skipped})")
                };
                if stopped {
                    j.stage = if is_ar() { "تم الإيقاف".into() } else { "stopped".into() };
                } else if let Some(e) = err {
                    j.err = Some(e);
                } else {
                    j.done = j.total;
                    j.stage = if is_ar() { "انتهى الاستيراد".into() } else { "import finished".into() };
                }
            }
            let items = scan_col_m(slug);
            let _ = tx.send(Ev::ColItems { slug: slug.to_string(), items });
            ctx2.request_repaint();
        });
    }
}

fn draw_col(app: &mut MobileApp, ui: &mut egui::Ui, screen: Rect, top: f32, safe_bottom: f32, t: f64) {
    let c = pal();
    let rtl = is_ar();
    let w = screen.width();
    let pad = 12.0_f32;
    let bottom = screen.bottom() - safe_bottom;
    let area = Rect::from_min_max(Pos2::new(screen.left(), top), Pos2::new(screen.right(), bottom));
    let cur = app.col_char.min(COL_CHARS.len() - 1);
    let job = app.col_job.lock().map(|j| j.clone()).unwrap_or_default();
    let running = job.running;
    let inner_w = (w - pad * 2.0).max(100.0);
    if running {
        ui.ctx().request_repaint_after(Duration::from_millis(150));
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        egui::ScrollArea::vertical().id_salt("col_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(inner_w);
                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);

                    // ---------- character chips ----------
                    let gap = 8.0_f32;
                    let chip_w = (inner_w - gap) / 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for (i, (slug, name, game)) in COL_CHARS.iter().enumerate() {
                            let sel = cur == i;
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(chip_w, 62.0), Sense::hover());
                            let resp = tap(ui, rect, ("colchar", i));
                            let p = ui.painter().clone();
                            p.rect_filled(rect, CornerRadius::same(14), if sel { c.surf2 } else { c.surf });
                            p.rect_stroke(
                                rect,
                                CornerRadius::same(14),
                                Stroke::new(if sel { 1.4 } else { 1.0 }, if sel { c.accent } else { c.border }),
                                egui::StrokeKind::Inside,
                            );
                            let n = col_count_m(slug);
                            let ic_col = if sel { c.accent } else { c.muted };
                            if rtl {
                                paint_icon(&p, Pos2::new(rect.right() - 22.0, rect.top() + 20.0), IC_SPARKLES, 13.0, ic_col);
                                p.text(Pos2::new(rect.right() - 42.0, rect.top() + 20.0), Align2::RIGHT_CENTER, name.to_string(), medium(14.0), c.text);
                                p.text(Pos2::new(rect.right() - 14.0, rect.top() + 44.0), Align2::RIGHT_CENTER, format!("{game} · {n}"), reg(11.0), c.muted);
                            } else {
                                paint_icon(&p, Pos2::new(rect.left() + 22.0, rect.top() + 20.0), IC_SPARKLES, 13.0, ic_col);
                                p.text(Pos2::new(rect.left() + 42.0, rect.top() + 20.0), Align2::LEFT_CENTER, name.to_string(), medium(14.0), c.text);
                                p.text(Pos2::new(rect.left() + 14.0, rect.top() + 44.0), Align2::LEFT_CENTER, format!("{game} · {n} {}", tr("saved", "محفوظة")), reg(11.0), c.muted);
                            }
                            if resp.clicked() && !running && cur != i {
                                app.col_char = i;
                                app.col_viewer = None;
                                app.col_del_confirm = false;
                                app.refresh_col_async();
                            }
                        }
                    });

                    // ---------- how many pictures ----------
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(T(tr("Pictures to import", "عدد الصور"))).font(reg(12.0)).color(c.muted));
                        for cnt in COL_COUNTS {
                            let sel = app.col_count == cnt;
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(44.0, 34.0), Sense::hover());
                            let resp = if running { ui.interact(rect, ui.id().with(("colcnt", cnt)), Sense::hover()) } else { tap(ui, rect, ("colcnt", cnt)) };
                            let p = ui.painter().clone();
                            p.rect_filled(rect, CornerRadius::same(10), if sel { c.accent_bg } else { c.surf });
                            p.rect_stroke(
                                rect,
                                CornerRadius::same(10),
                                Stroke::new(1.0, if sel { c.accent } else { c.border }),
                                egui::StrokeKind::Inside,
                            );
                            p.text(
                                rect.center(),
                                Align2::CENTER_CENTER,
                                format!("{cnt}"),
                                medium(13.5),
                                if sel { c.accent } else if running { c.dim } else { c.muted },
                            );
                            if resp.clicked() {
                                app.col_count = cnt;
                            }
                        }
                    });

                    // ---------- import / stop button ----------
                    ui.add_space(10.0);
                    let (brect, _) = ui.allocate_exact_size(Vec2::new(inner_w, 46.0), Sense::hover());
                    let name = COL_CHARS[cur].1;
                    if running {
                        let resp = tap(ui, brect, "col_stop");
                        let p = ui.painter().clone();
                        p.rect_filled(brect, CornerRadius::same(14), c.surf2);
                        p.rect_stroke(brect, CornerRadius::same(14), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);
                        let lbl = T(tr("Stop importing", "إيقاف الاستيراد"));
                        let tw = ui.fonts_mut(|f| f.layout_no_wrap(lbl.clone(), medium(14.5), c.red).size().x);
                        let ix = brect.center().x - tw * 0.5 - 12.0;
                        paint_icon(&p, Pos2::new(ix, brect.center().y), IC_X, 14.0, c.red);
                        p.text(Pos2::new(ix + 22.0, brect.center().y), Align2::LEFT_CENTER, lbl, medium(14.5), c.red);
                        if resp.clicked() {
                            app.col_cancel.store(true, Ordering::SeqCst);
                            app.toast(msg("Stopping…", "جارٍ الإيقاف…"));
                        }
                    } else {
                        let resp = tap(ui, brect, "col_import");
                        let hv = resp.is_pointer_button_down_on();
                        let p = ui.painter().clone();
                        p.rect_filled(brect, CornerRadius::same(14), if hv { c.accent.gamma_multiply(0.82) } else { c.accent });
                        let lbl = if is_ar() {
                            format!("استيراد {} · {} صور", name, app.col_count)
                        } else {
                            format!("Import {} · {} pictures", name, app.col_count)
                        };
                        p.text(brect.center(), Align2::CENTER_CENTER, T(&lbl), medium(15.0), c.on_accent);
                        if resp.clicked() {
                            app.start_col_import(ui.ctx());
                        }
                    }

                    // ---------- progress ----------
                    if running {
                        ui.add_space(10.0);
                        let (prect, _) = ui.allocate_exact_size(Vec2::new(inner_w, 10.0), Sense::hover());
                        let frac = if job.total > 0 { (job.done as f32 / job.total as f32).clamp(0.0, 1.0) } else { 0.0 };
                        let p = ui.painter().clone();
                        p.rect_filled(prect, CornerRadius::same(5), c.surf2);
                        if frac > 0.0 {
                            let fill = Rect::from_min_size(prect.min, Vec2::new((prect.width() * frac).max(8.0), prect.height()));
                            p.rect_filled(fill, CornerRadius::same(5), c.accent);
                        }
                        ui.add_space(6.0);
                        let pulse = 0.72 + 0.28 * ((t * 2.6).sin() as f32).abs();
                        ui.label(RichText::new(T(&job.stage)).font(reg(12.0)).color(c.muted.gamma_multiply(pulse)));
                    }

                    // ---------- result / error ----------
                    if let Some(e) = &job.err {
                        ui.add_space(8.0);
                        for ln in wrap_logical(ui, e, reg(12.0), inner_w) {
                            ui.label(RichText::new(T(&ln)).font(reg(12.0)).color(c.red));
                        }
                    }
                    if !job.note.is_empty() && !running {
                        ui.add_space(8.0);
                        ui.label(RichText::new(T(&job.note)).font(reg(12.0)).color(if job.err.is_some() { c.amber } else { c.green }));
                    }

                    // ---------- gallery ----------
                    ui.add_space(12.0);
                    if app.col_items.is_empty() {
                        if app.col_ready && !running {
                            let (erect, _) = ui.allocate_exact_size(Vec2::new(inner_w, 230.0), Sense::hover());
                            let p = ui.painter().clone();
                            let ic = Pos2::new(erect.center().x, erect.top() + 66.0);
                            p.rect_filled(Rect::from_center_size(ic, Vec2::splat(76.0)), CornerRadius::same(22), c.surf);
                            paint_icon(&p, ic, IC_SPARKLES, 30.0, c.dim);
                            p.text(Pos2::new(erect.center().x, erect.top() + 128.0), Align2::CENTER_CENTER, T(tr("No pictures yet", "لا توجد صور بعد")), medium(16.0), c.text);
                            let hint = tr(
                                "Press Import above to download the collection from the internet.",
                                "اضغط استيراد بالأعلى لتنزيل المجموعة من الإنترنت.",
                            );
                            for (li, ln) in wrap_logical(ui, hint, reg(12.5), inner_w - 30.0).iter().enumerate() {
                                p.text(Pos2::new(erect.center().x, erect.top() + 154.0 + li as f32 * 18.0), Align2::CENTER_CENTER, T(ln), reg(12.5), c.muted);
                            }
                        }
                    } else {
                        let gap = 6.0_f32;
                        let target_h = (w * 0.27).clamp(92.0, 136.0);
                        let avail_w = inner_w;
                        let mut rows: Vec<(Vec<usize>, f32)> = Vec::new();
                        let mut cur_row: Vec<usize> = Vec::new();
                        let mut aspect_sum = 0.0_f32;
                        for (i, it) in app.col_items.iter().enumerate() {
                            let a = it.w as f32 / it.h as f32;
                            cur_row.push(i);
                            aspect_sum += a;
                            let n = cur_row.len() as f32;
                            let row_h = (avail_w - gap * (n - 1.0)) / aspect_sum;
                            if row_h <= target_h {
                                rows.push((std::mem::take(&mut cur_row), row_h.clamp(78.0, target_h + 40.0)));
                                aspect_sum = 0.0;
                            }
                        }
                        if !cur_row.is_empty() {
                            let n = cur_row.len() as f32;
                            let row_h = ((avail_w - gap * (n - 1.0)) / aspect_sum).min(target_h).max(78.0);
                            rows.push((cur_row, row_h));
                        }
                        let total_h: f32 = rows.iter().map(|r| r.1).sum::<f32>() + gap * rows.len().saturating_sub(1) as f32 + 8.0;
                        let (block, _) = ui.allocate_exact_size(Vec2::new(avail_w, total_h), Sense::hover());
                        let x0 = block.left();
                        let mut y = block.top();
                        for (idxs, rh) in rows.iter() {
                            let mut x = x0;
                            for &idx in idxs {
                                let item = match app.col_items.get(idx) {
                                    Some(it) => it.clone(),
                                    None => continue,
                                };
                                let tw = (rh * (item.w as f32 / item.h as f32)).min(avail_w);
                                let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(tw, *rh));
                                x += tw + gap;
                                if !ui.clip_rect().intersects(rect) {
                                    continue;
                                }
                                let resp = tap(ui, rect, ("coltile", idx));
                                let locked = !app.nsfw_unlocked;
                                if locked {
                                    let p = ui.painter().clone();
                                    p.rect_filled(rect, CornerRadius::same(12), c.surf2);
                                    p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
                                    let pulse = 0.80 + 0.20 * ((t * 2.0).sin() as f32).abs();
                                    paint_icon(&p, Pos2::new(rect.center().x, rect.center().y - 10.0), IC_LOCK, 22.0, c.muted.gamma_multiply(pulse));
                                    if rect.width() > 84.0 {
                                        p.text(Pos2::new(rect.center().x, rect.center().y + 14.0), Align2::CENTER_CENTER, T(tr("NSFW · locked", "NSFW · مقفل")), medium(10.0), c.muted);
                                    }
                                    if resp.clicked() {
                                        app.pin_open = true;
                                        app.pin_code.clear();
                                        app.pin_err = false;
                                        app.close_ime();
                                    }
                                } else {
                                    if let Some(tex) = lib_req_tex(app, ui.ctx(), &item.path, false) {
                                        let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size())).corner_radius(12);
                                        img.paint_at(ui, rect);
                                    } else {
                                        let p = ui.painter().clone();
                                        p.rect_filled(rect, CornerRadius::same(12), c.surf2);
                                        let pulse = 0.4 + 0.35 * ((t * 2.2).sin() as f32).abs();
                                        paint_icon(&p, rect.center(), IC_IMAGE, 20.0, c.dim.gamma_multiply(pulse));
                                    }
                                    if resp.clicked() {
                                        app.col_viewer = Some(idx);
                                        app.col_viewer_t0 = ui.input(|i| i.time);
                                        app.col_del_confirm = false;
                                    }
                                }
                            }
                            y += rh + gap;
                        }
                    }

                    ui.add_space(10.0);
                    let hint = tr(
                        "Imports existing NSFW art from the Danbooru public gallery for personal offline viewing (needs internet). Full-resolution originals only, no comics/manga; adult fictional characters only — loli/shota/child/young tags are always excluded. Artist rights remain with their authors.",
                        "يستورد صور NSFW موجودة من معرض Danbooru العام للاستخدام الشخصي بدون إنترنت (محتاج اتصال). نسخ أصلية كاملة الدقة فقط، بدون كوميك/مانجا؛ شخصيات خيالية بالغة فقط — وسوم loli/shota/child/young مستبعدة دائمًا. حقوق الرسومات لأصحابها.",
                    );
                    for ln in wrap_logical(ui, hint, reg(10.5), inner_w) {
                        ui.label(RichText::new(T(&ln)).font(reg(10.5)).color(c.dim));
                    }
                    ui.add_space(18.0);
                });
            });
        });
    });
}

fn draw_col_viewer(app: &mut MobileApp, ctx: &egui::Context, screen: Rect) {
    let Some(vi0) = app.col_viewer else { return };
    if app.locked {
        return;
    }
    if !app.nsfw_unlocked || app.col_items.is_empty() {
        app.col_viewer = None;
        return;
    }
    let n = app.col_items.len();
    let vi = vi0.min(n - 1);
    let item = app.col_items[vi].clone();
    let c = pal();
    let k = anim_bool(ctx, "colv_k", true, 0.20);
    egui::Area::new(egui::Id::new("col_viewer_area")).order(egui::Order::Tooltip).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (full, _bg) = ui.allocate_exact_size(screen.size(), Sense::click());
        let origin = full.min;
        let w = screen.width();
        let h = screen.height();
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::same(0), Color32::from_rgba_unmultiplied(8, 8, 10, (246.0 * k.clamp(0.0, 1.0)) as u8));

        // ---- top bar: counter + delete / share / save / close ----
        let top_y = origin.y + 44.0;
        let close_rect = Rect::from_center_size(Pos2::new(origin.x + w - 32.0, top_y), Vec2::splat(44.0));
        let save_rect = Rect::from_center_size(Pos2::new(close_rect.left() - 26.0, top_y), Vec2::splat(44.0));
        let share_rect = Rect::from_center_size(Pos2::new(save_rect.left() - 26.0, top_y), Vec2::splat(44.0));
        let del_rect = Rect::from_center_size(Pos2::new(share_rect.left() - 26.0, top_y), Vec2::splat(44.0));

        let cr = tap(ui, close_rect, "colv_close");
        p.circle_filled(close_rect.center(), 21.0, c.surf2);
        paint_icon(&p, close_rect.center(), IC_X, 19.0, c.text);
        if cr.clicked() {
            app.col_viewer = None;
            app.col_del_confirm = false;
            return;
        }
        let sr = tap(ui, save_rect, "colv_save");
        p.circle_filled(save_rect.center(), 21.0, c.surf2);
        paint_icon(&p, save_rect.center(), IC_DOWNLOAD, 18.0, c.text);
        if sr.clicked() {
            let fname = item.path.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| format!("OpenStudio_{}.png", lib_now_ms()));
            if abridge::save_to_pictures(&item.path.to_string_lossy(), &fname) {
                app.toast(msg("Saved to phone Pictures", "تم الحفظ في صور الهاتف"));
            } else {
                app.toast(msg("Could not save the image", "تعذّر حفظ الصورة"));
            }
        }
        let shr = tap(ui, share_rect, "colv_share");
        p.circle_filled(share_rect.center(), 21.0, c.surf2);
        paint_icon(&p, share_rect.center(), IC_SHARE, 18.0, c.text);
        if shr.clicked() {
            abridge::share_image(&item.path.to_string_lossy());
        }
        let dr = tap(ui, del_rect, "colv_delete");
        p.circle_filled(del_rect.center(), 21.0, if app.col_del_confirm { c.red } else { c.surf2 });
        paint_icon(&p, del_rect.center(), IC_TRASH, 17.0, if app.col_del_confirm { Color32::WHITE } else { c.text });
        if dr.clicked() {
            if app.col_del_confirm {
                let _ = std::fs::remove_file(&item.path);
                let gone = item.path.clone();
                app.col_items.retain(|it| it.path != gone);
                app.lib_tex.retain(|(pp, _), _| pp != &gone);
                app.lib_tex_used.retain(|(pp, _), _| pp != &gone);
                app.lib_failed.retain(|(pp, _)| pp != &gone);
                app.col_del_confirm = false;
                app.toast(msg("Picture removed", "تم حذف الصورة"));
                if app.col_items.is_empty() {
                    app.col_viewer = None;
                } else {
                    app.col_viewer = Some(vi.min(app.col_items.len() - 1));
                }
                return;
            } else {
                app.col_del_confirm = true;
            }
        }
        let counter = if app.col_del_confirm {
            tr("Tap delete again to remove", "اضغط الحذف مرة أخرى للحذف").to_string()
        } else {
            format!("{} / {}", vi + 1, n)
        };
        p.text(Pos2::new(origin.x + 20.0, top_y), Align2::LEFT_CENTER, T(&counter), reg(13.0), if app.col_del_confirm { c.red } else { Color32::from_rgb(190, 190, 194) });

        // ---- picture ----
        let top_h = 84.0_f32;
        let img_area = Rect::from_min_max(Pos2::new(origin.x + 12.0, origin.y + top_h), Pos2::new(origin.x + w - 12.0, origin.y + h - 24.0));
        let (iw, ih) = (item.w as f32, item.h as f32);
        let sc = (img_area.width() / iw).min(img_area.height() / ih) * (0.95 + 0.05 * ease_out(k));
        let size = Vec2::new((iw * sc).max(1.0), (ih * sc).max(1.0));
        let rect = Rect::from_center_size(img_area.center(), size);
        let tex = lib_req_tex(app, ctx, &item.path, true).or_else(|| lib_req_tex(app, ctx, &item.path, false));
        match tex {
            Some(tex) => {
                let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), size)).corner_radius(14);
                img.paint_at(ui, rect);
            }
            None => {
                p.rect_filled(rect, CornerRadius::same(14), c.surf);
                let pulse = 0.4 + 0.35 * ((ctx.input(|i| i.time) * 2.2).sin() as f32).abs();
                paint_icon(&p, rect.center(), IC_IMAGE, 30.0, c.dim.gamma_multiply(pulse));
            }
        }
        p.rect_stroke(rect, CornerRadius::same(14), Stroke::new(1.0, c.border_hi), egui::StrokeKind::Inside);

        // ---- browse: tap left / right edges of the picture area ----
        if n > 1 {
            let zone = 54.0_f32;
            let prev_rect = Rect::from_min_max(Pos2::new(img_area.left(), img_area.top()), Pos2::new(img_area.left() + zone, img_area.bottom()));
            let next_rect = Rect::from_min_max(Pos2::new(img_area.right() - zone, img_area.top()), Pos2::new(img_area.right(), img_area.bottom()));
            if vi > 0 {
                let pr = tap(ui, prev_rect, "colv_prev");
                let cxp = img_area.left() + 22.0;
                let cyp = img_area.center().y;
                p.circle_filled(Pos2::new(cxp, cyp), 19.0, Color32::from_rgba_unmultiplied(10, 10, 12, 170));
                p.line_segment([Pos2::new(cxp + 4.0, cyp - 7.0), Pos2::new(cxp - 3.0, cyp)], Stroke::new(2.2, Color32::from_rgb(236, 236, 238)));
                p.line_segment([Pos2::new(cxp - 3.0, cyp), Pos2::new(cxp + 4.0, cyp + 7.0)], Stroke::new(2.2, Color32::from_rgb(236, 236, 238)));
                if pr.clicked() {
                    app.col_viewer = Some(vi - 1);
                    app.col_del_confirm = false;
                }
            }
            if vi + 1 < n {
                let nr = tap(ui, next_rect, "colv_next");
                let cxp = img_area.right() - 22.0;
                let cyp = img_area.center().y;
                p.circle_filled(Pos2::new(cxp, cyp), 19.0, Color32::from_rgba_unmultiplied(10, 10, 12, 170));
                p.line_segment([Pos2::new(cxp - 4.0, cyp - 7.0), Pos2::new(cxp + 3.0, cyp)], Stroke::new(2.2, Color32::from_rgb(236, 236, 238)));
                p.line_segment([Pos2::new(cxp + 3.0, cyp), Pos2::new(cxp - 4.0, cyp + 7.0)], Stroke::new(2.2, Color32::from_rgb(236, 236, 238)));
                if nr.clicked() {
                    app.col_viewer = Some(vi + 1);
                    app.col_del_confirm = false;
                }
            }
        }
    });
}
