// ====================================================================================================
// Colisiumos — curated NSFW character collections (adult fictional characters), generated locally
// with the installed NoobAI-XL / Illustrious XL model and saved to Pictures\Library\Colisiumos.
// ====================================================================================================

struct ColChar {
    name: &'static str,
    slug: &'static str,
    subtitle: &'static str,
    core: &'static str,
    presets: &'static [&'static str],
}
const COL_CHARS: [ColChar; 2] = [
    ColChar {
        name: "Android 18",
        slug: "android_18",
        subtitle: "Dragon Ball · blonde bob · blue eyes · hot NSFW set",
        core: "android 18, dragon ball, 1girl, solo, short blonde hair, blue eyes, blue eyes, red ribbon, earrings, large breasts, curvy",
        presets: &[
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, completely nude, nipples, pussy, lying on bed, seductive smile, looking at viewer, spread legs, bedroom, warm soft lighting, detailed skin, shiny skin",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, nude, wet, wet skin, wet hair, shower, steam, water droplets, standing, hand on hip, blushing, looking at viewer, bathroom, cinematic lighting",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, nude, breasts out, nipples, pussy, sitting on couch, legs spread, leaning back, arms behind head, seductive, living room, soft evening light",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, micro bikini, bikini, breasts, string bikini, poolside, wet skin, sunlight, kneeling, looking at viewer, beach, blue sky, detailed skin",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, nude, on back, bed, arms up, arched back, pussy, nipples, spread legs, sex, pov, dim bedroom, warm lamp light, heavy blush",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, black lace lingerie, lingerie, bra pulled down, breasts out, nipples, panties aside, pussy, standing, mirror selfie, hotel room, soft light",
        ],
    },
    ColChar {
        name: "Chun-Li",
        slug: "chun_li",
        subtitle: "Street Fighter · hair buns · thick thighs · hot NSFW set",
        core: "chun-li, street fighter, 1girl, solo, brown hair, hair buns, hair ribbon, brown eyes, muscular female, thick thighs, large breasts, curvy",
        presets: &[
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, completely nude, nipples, pussy, lying on bed, seductive smile, looking at viewer, spread legs, bedroom, warm soft lighting, detailed skin, shiny skin",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, nude, wet, wet skin, shower, steam, water droplets, standing, hand on hip, blushing, looking at viewer, bathroom, cinematic lighting",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, nude, breasts out, nipples, pussy, sitting, legs spread, leaning back, arms behind head, seductive, dojo, wooden floor, soft sunset light",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, blue qipao, chinese dress, torn dress, exposed breasts, nip slip, panties, pussy, thighs, kneeling, looking at viewer, night city, neon lights",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, nude, on back, bed, arms up, arched back, pussy, nipples, spread legs, sex, pov, dim bedroom, warm lamp light, heavy blush",
            "masterpiece, best quality, newest, absurdres, highres, ultra-detailed, nsfw, explicit, red lingerie, lace lingerie, bra pulled down, breasts out, nipples, panties aside, pussy, standing, mirror selfie, hotel room, soft light",
        ],
    },
];
const COL_SIZE: (u32, u32) = (832, 1216);
const COL_COUNTS: [u32; 3] = [8, 12, 20];

#[derive(Clone, Default)]
struct ColJob {
    running: bool,
    char_idx: usize,
    total: u32,
    done: u32,
    stage: String,
    prog: f32,
    err: Option<String>,
    note: String,
}
static COL_JOB: OnceLock<Mutex<ColJob>> = OnceLock::new();
fn col_job() -> &'static Mutex<ColJob> {
    COL_JOB.get_or_init(|| Mutex::new(ColJob::default()))
}
fn col_job_snapshot() -> ColJob {
    col_job().lock().map(|j| j.clone()).unwrap_or_default()
}
fn col_running() -> bool {
    col_job().lock().map(|j| j.running).unwrap_or(false)
}
fn update_col_job(f: impl FnOnce(&mut ColJob)) {
    if let Ok(mut j) = col_job().lock() {
        f(&mut j);
    }
    if let Some(c) = MGR_CTX.get() {
        c.request_repaint();
    }
}
fn col_dir(slug: &str) -> PathBuf {
    library_dir().join("Colisiumos").join(slug)
}
fn list_col_images(slug: &str) -> Vec<PathBuf> {
    let mut out: Vec<(u64, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(col_dir(slug)) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                let t = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
                out.push((t, p));
            }
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|(_, p)| p).collect()
}
fn col_thumb(ctx: &egui::Context, path: &std::path::Path, cache: &mut HashMap<PathBuf, egui::TextureHandle>) -> Option<egui::TextureHandle> {
    if let Some(t) = cache.get(path) {
        return Some(t.clone());
    }
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let rgba = img.thumbnail(420, 420).to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let col = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
    let name = path.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let tex = ctx.load_texture(format!("col_{name}_{w}"), col, egui::TextureOptions::LINEAR);
    cache.insert(path.to_path_buf(), tex.clone());
    Some(tex)
}

fn col_model() -> Option<ModelKind> {
    if model_present(ModelKind::NoobAI) {
        Some(ModelKind::NoobAI)
    } else if model_present(ModelKind::Illustrious) {
        Some(ModelKind::Illustrious)
    } else {
        None
    }
}

/// Queue one SDXL workflow on ComfyUI and wait for its image (bytes).
fn col_run_one(gp: &GenParams, prefix: &str) -> Result<Vec<u8>, String> {
    let a = agent(Duration::from_secs(60));
    let graph = build_graph(gp, prefix);
    let client_id = format!("open-studio-col-{}-{}", now_millis(), gp.seed);
    let resp = match a.post(&format!("{COMFY_URL}/prompt")).send_json(json!({"prompt": graph, "client_id": client_id})) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let detail: String = r.into_string().unwrap_or_default().chars().take(360).collect();
            return Err(format!("ComfyUI rejected the prompt (HTTP {code}): {detail}"));
        }
        Err(e) => return Err(format!("POST /prompt failed: {e}")),
    };
    let v: serde_json::Value = resp.into_json().map_err(|e| format!("bad /prompt response: {e}"))?;
    let pid = v.get("prompt_id").and_then(|x| x.as_str()).ok_or("no prompt_id in response")?.to_string();
    let t0 = Instant::now();
    let hist = agent(Duration::from_secs(20));
    loop {
        if GEN_CANCEL.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        if let Ok(r) = hist.get(&format!("{COMFY_URL}/history/{pid}")).call() {
            if let Ok(hv) = r.into_json::<serde_json::Value>() {
                if let Some(entry) = hv.get(&pid) {
                    let st = entry.get("status").and_then(|s| s.get("status_str")).and_then(|s| s.as_str()).unwrap_or("");
                    if st == "error" {
                        let body = entry.get("status").map(|s| s.to_string()).unwrap_or_default();
                        return Err(format!("ComfyUI error: {}", body.chars().take(300).collect::<String>()));
                    }
                    if let Some(outs) = entry.get("outputs").and_then(|o| o.as_object()) {
                        for (_nid, o) in outs {
                            if let Some(imgs) = o.get("images").and_then(|i| i.as_array()) {
                                if let Some(im) = imgs.first() {
                                    let filename = im.get("filename").and_then(|x| x.as_str()).unwrap_or("");
                                    let subfolder = im.get("subfolder").and_then(|x| x.as_str()).unwrap_or("");
                                    let typ = im.get("type").and_then(|x| x.as_str()).unwrap_or("output");
                                    if filename.is_empty() {
                                        continue;
                                    }
                                    let mut bytes: Vec<u8> = Vec::new();
                                    agent(Duration::from_secs(60))
                                        .get(&format!("{COMFY_URL}/view"))
                                        .query("filename", filename)
                                        .query("subfolder", subfolder)
                                        .query("type", typ)
                                        .call()
                                        .map_err(|e| format!("GET /view failed: {e}"))?
                                        .into_reader()
                                        .read_to_end(&mut bytes)
                                        .map_err(|e| format!("read image failed: {e}"))?;
                                    return Ok(bytes);
                                }
                            }
                        }
                    }
                    if st == "success" {
                        return Err("ComfyUI finished but produced no image".into());
                    }
                }
            }
        }
        if t0.elapsed().as_secs() > 600 {
            return Err("timed out waiting for the image (10 min)".into());
        }
        thread::sleep(Duration::from_millis(250));
    }
}


/// Tag used on the Danbooru public gallery for each character.
fn col_char_tag(slug: &str) -> &'static str {
    match slug {
        "chun_li" => "chun-li",
        _ => "android_18",
    }
}

/// Import an existing NSFW collection from the internet (Danbooru public JSON API, explicit rating).
/// Only adult fictional characters: tags loli / shota / child / young are always excluded.
fn col_import(char_idx: usize, count: u32, ctx: &egui::Context) -> Result<(), String> {
    let ch = COL_CHARS.get(char_idx).ok_or("bad character")?;
    if col_running() {
        return Err(ms("An import is already running", "يوجد استيراد شغّال بالفعل"));
    }
    let count = count.clamp(1, 40);
    let slug = ch.slug;
    let name = ch.name;
    GEN_CANCEL.store(false, Ordering::SeqCst);
    update_col_job(|j| {
        *j = ColJob { running: true, char_idx, total: count, done: 0, stage: ms("searching the gallery…", "جارٍ البحث في المعرض…"), prog: 0.0, err: None, note: String::new() };
    });
    ctx.request_repaint();
    let ctx2 = ctx.clone();
    thread::spawn(move || {
        let dir = col_dir(slug);
        let _ = std::fs::create_dir_all(&dir);
        let tag = col_char_tag(slug);
        let url = format!(
            "https://danbooru.donmai.us/posts.json?tags={}+rating%3Aexplicit&limit=200",
            urlenc(tag)
        );
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout(Duration::from_secs(40)).build();
        let mut err: Option<String> = None;
        let mut made = 0u32;
        let mut skipped = 0u32;
        let resp = agent.get(&url).set("User-Agent", "OpenStudio/1.9 (local personal app)").call();
        let mut posts: Vec<serde_json::Value> = Vec::new();
        match resp {
            Ok(r) => match r.into_json::<serde_json::Value>() {
                Ok(serde_json::Value::Array(arr)) => posts = arr,
                _ => err = Some("the gallery returned an unexpected answer".into()),
            },
            Err(ureq::Error::Status(code, _)) => err = Some(format!("the gallery refused the request (HTTP {code}) — try again later")),
            Err(e) => err = Some(format!("internet request failed: {e}")),
        }
        // highest quality first: full-resolution illustrations only (skip comics/manga/low-res/animated), sorted by score
        posts.retain(|p| {
            let tags = p.get("tag_string").and_then(|x| x.as_str()).unwrap_or("");
            let w = p.get("image_width").and_then(|x| x.as_u64()).unwrap_or(0);
            let sz = p.get("file_size").and_then(|x| x.as_u64()).unwrap_or(0);
            let ext = p.get("file_ext").and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase();
            matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp")
                && w >= 1000
                && sz >= 250_000
                && !tags.split_whitespace().any(|t| matches!(t, "animated" | "comic" | "manga" | "monochrome" | "greyscale" | "sketch" | "chibi" | "lowres"))
        });
        posts.sort_by_key(|p| std::cmp::Reverse(p.get("score").and_then(|x| x.as_i64()).unwrap_or(0)));
        for post in &posts {
            if GEN_CANCEL.load(Ordering::SeqCst) {
                break;
            }
            if made >= count {
                break;
            }
            let id = post.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
            if id == 0 {
                continue;
            }
            // adult-only safety filter: skip any post tagged with underage-related tags
            let tags_str = post.get("tag_string").and_then(|x| x.as_str()).unwrap_or("");
            const BANNED: [&str; 12] = ["loli", "shota", "child", "young", "underage", "toddler", "infant", "baby", "aged_down", "middle_school", "elementary_school", "kindergarten"];
            if tags_str.split_whitespace().any(|w| BANNED.contains(&w)) {
                skipped += 1;
                continue;
            }
            let ext = post.get("file_ext").and_then(|x| x.as_str()).unwrap_or("jpg").to_ascii_lowercase();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
                skipped += 1; // videos are skipped ? pictures only
                continue;
            }
            let file_url = post.get("file_url").and_then(|x| x.as_str()).filter(|u| !u.is_empty()).or_else(|| post.get("large_file_url").and_then(|x| x.as_str())).unwrap_or("");
            if file_url.is_empty() {
                skipped += 1;
                continue;
            }
            let dest = dir.join(format!("web_{id}.{ext}"));
            if dest.is_file() {
                continue; // already imported earlier
            }
            update_col_job(|j| {
                j.stage = if is_ar() { format!("{} · {} {}/{} · جارٍ تنزيل الصورة…", name, "تحميل", made + 1, count) } else { format!("{} · downloading {}/{}…", name, made + 1, count) };
            });
            match agent.get(file_url).set("User-Agent", "OpenStudio/1.9 (local personal app)").call() {
                Ok(r) => {
                    let mut bytes: Vec<u8> = Vec::new();
                    if r.into_reader().read_to_end(&mut bytes).is_ok() && bytes.len() > 4000 {
                        if std::fs::write(&dest, &bytes).is_ok() {
                            made += 1;
                            update_col_job(|j| {
                                j.done = made;
                                j.prog = made as f32 / count as f32;
                            });
                        }
                    }
                }
                Err(_) => {
                    skipped += 1;
                }
            }
            thread::sleep(Duration::from_millis(350));
        }
        if err.is_none() && made == 0 {
            err = Some(ms("no new pictures could be imported (gallery empty, blocked or already imported)", "لم يتم استيراد صور جديدة (المعرض فارغ أو محجوب أو تم استيرادها بالفعل)"));
        }
        let stopped = GEN_CANCEL.load(Ordering::SeqCst);
        update_col_job(|j| {
            j.running = false;
            j.note = format!("{} {} ({skipped} {})", tr("imported:", "تم استيراد:"), made, tr("skipped", "تم تخطي"));
            if stopped {
                j.stage = ms("stopped", "تم الإيقاف").to_string();
            } else if let Some(e) = err {
                j.err = Some(e);
            } else {
                j.prog = 1.0;
                j.stage = ms("import finished", "انتهى الاستيراد").to_string();
            }
        });
        ctx2.request_repaint();
    });
    Ok(())
}

/// Start generating a collection for character `char_idx` (count images). Errors are toast-ready.
fn col_start(char_idx: usize, count: u32, ctx: &egui::Context) -> Result<(), String> {
    let ch = COL_CHARS.get(char_idx).ok_or("bad character")?;
    let Some(model) = col_model() else {
        return Err(ms("Download NoobAI-XL v1.1 or Illustrious XL first (Runtimes & Models)", "نزّل NoobAI-XL v1.1 أو Illustrious XL أولًا (البرامج والنماذج)"));
    };
    if !comfy_up(true) {
        return Err(ms("ComfyUI is not ready yet — it unlocks automatically when online", "ComfyUI غير جاهز بعد — يُفتح تلقائيًا عند الاتصال"));
    }
    if col_running() || anim_running() {
        return Err(ms("A collection is already being generated", "يتم بالفعل إنشاء مجموعة"));
    }
    if ACTIVE_GEN.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        let what = match vram_active() {
            Some((o, by)) if by == VRAM_BY_PHONE => format!("{} — {}", o.label(), tr("the phone is using the GPU", "الهاتف يستخدم الكارت")),
            Some((o, _)) => format!("{} — {}", o.label(), tr("wait for it to finish", "انتظر حتى ينتهي")),
            None => ms("PC is busy", "الحاسوب مشغول"),
        };
        return Err(what);
    }
    let count = count.clamp(1, 12);
    let slug = ch.slug;
    let core = ch.core;
    let presets: Vec<&'static str> = ch.presets.to_vec();
    let name = ch.name;
    update_col_job(|j| {
        *j = ColJob { running: true, char_idx, total: count, done: 0, stage: ms("starting…", "جارٍ البدء…"), prog: 0.0, err: None, note: String::new() };
    });
    ctx.request_repaint();
    let ctx2 = ctx.clone();
    thread::spawn(move || {
        GEN_CANCEL.store(false, Ordering::SeqCst);
        vram_prepare_switch(VramOwnerKind::Image(model));
        let token = vram_begin(VramOwnerKind::Image(model), VRAM_BY_PC);
        let dir = col_dir(slug);
        let _ = std::fs::create_dir_all(&dir);
        let mut last_err: Option<String> = None;
        let mut made = 0u32;
        let base_p = presets.len().max(1) as u32;
        let start_k = (now_millis() as u64 % base_p as u64) as u32;
        for k in 0..count {
            if GEN_CANCEL.load(Ordering::SeqCst) {
                last_err = Some("stopped".into());
                break;
            }
            let preset = presets[((start_k + k) % base_p) as usize];
            let prompt = format!("{core}, {preset}");
            let seed = new_seed();
            let mut gp = GenParams::new(prompt, model, COL_SIZE.0, COL_SIZE.1, seed);
            gp.negative = String::new(); // build_graph fills the model's tuned negative
            gp.quality = false;
            update_col_job(|j| {
                j.done = k;
                j.prog = k as f32 / count as f32;
                j.stage = if is_ar() {
                    format!("{} · {}/{} · {}", name, k + 1, count, "جارٍ توليد الصورة…")
                } else {
                    format!("{} · {}/{} · generating image…", name, k + 1, count)
                };
            });
            let prefix = format!("OpenStudio/col_{slug}_{}", now_millis());
            let res = col_run_one(&gp, &prefix);
            match res {
                Ok(bytes) => {
                    vram_resident(VramOwnerKind::Image(model), VRAM_BY_PC);
                    let path = dir.join(format!("{slug}_{:02}_{}.png", (start_k + k) % 99 + 1, seed));
                    if let Err(e) = std::fs::write(&path, &bytes) {
                        last_err = Some(format!("cannot save image: {e}"));
                        break;
                    }
                    made += 1;
                    update_col_job(|j| {
                        j.done = k + 1;
                        j.prog = (k + 1) as f32 / count as f32;
                    });
                    // a short breath so VRAM/Library scanning stays responsive
                    thread::sleep(Duration::from_millis(120));
                }
                Err(e) => {
                    if e == "stopped" || GEN_CANCEL.load(Ordering::SeqCst) {
                        last_err = Some("stopped".into());
                    } else {
                        last_err = Some(e);
                    }
                    break;
                }
            }
        }
        let stopped = last_err.as_deref() == Some("stopped") || GEN_CANCEL.load(Ordering::SeqCst);
        update_col_job(|j| {
            j.running = false;
            if stopped {
                j.stage = ms("stopped", "تم الإيقاف").to_string();
                j.note = format!("{} {made}", tr("saved:", "محفوظ:"));
            } else if let Some(e) = &last_err {
                if made > 0 {
                    j.note = format!("{} {made}", tr("saved:", "محفوظ:"));
                }
                j.err = Some(e.clone());
            } else {
                j.prog = 1.0;
                j.stage = ms("collection ready", "المجموعة جاهزة").to_string();
                j.note = format!("{} {made}", tr("saved:", "محفوظ:"));
            }
        });
        vram_end(token);
        ACTIVE_GEN.store(false, Ordering::SeqCst);
        ctx2.request_repaint();
    });
    Ok(())
}

fn col_card_img(ui: &mut egui::Ui, tex: &egui::TextureHandle, size: Vec2) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let img = egui::Image::new(egui::load::SizedTexture::new(tex.id(), size)).corner_radius(10);
    img.paint_at(ui, rect);
    resp
}

fn draw_col_view(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>, ctx: &egui::Context) {
    let rtl = is_ar();
    let full = ui.max_rect();
    ui.painter().rect_filled(full, CornerRadius::same(0), c_bg());
    let pad_x = 22.0_f32;
    let header_h = 68.0_f32;
    let header = Rect::from_min_max(full.min, egui::pos2(full.right(), full.top() + header_h));
    let p = ui.painter().clone();
    let title = T(tr("Colisiumos", "كوليسيوموس"));
    let cur_idx = app.col_char.min(COL_CHARS.len() - 1);
    let sub_raw = format!("{} · {}", tr("NSFW character collections for adults", "مجموعات NSFW لشخصيات للبالغين"), COL_CHARS[cur_idx].name);
    let sub = T(&sub_raw);
    if rtl {
        p.text(egui::pos2(header.right() - pad_x, header.top() + 25.0), Align2::RIGHT_CENTER, title, FontId::new(20.0, FontFamily::Proportional), c_text());
        p.text(egui::pos2(header.right() - pad_x, header.top() + 47.0), Align2::RIGHT_CENTER, sub, FontId::new(11.0, FontFamily::Monospace), c_dim());
    } else {
        p.text(egui::pos2(header.left() + pad_x, header.top() + 25.0), Align2::LEFT_CENTER, title, FontId::new(20.0, FontFamily::Proportional), c_text());
        p.text(egui::pos2(header.left() + pad_x, header.top() + 47.0), Align2::LEFT_CENTER, sub, FontId::new(11.0, FontFamily::Monospace), c_dim());
    }
    let of_lbl = T(tr("Open folder", "فتح المجلد"));
    let of_sz = pill_size(ui, Some(IC_FOLDER_OPEN), &of_lbl, 32.0);
    let of_w = of_sz.x;
    let of_rect = Rect::from_min_size(egui::pos2(if rtl { header.left() + pad_x } else { header.right() - pad_x - of_w }, header.top() + 18.0), Vec2::new(of_w, 32.0));
    if pill_button(ui, of_rect, "col_open_folder", Some(IC_FOLDER_OPEN), &of_lbl, false).clicked() {
        actions.push(Action::ColOpenFolder);
    }

    let body = Rect::from_min_max(egui::pos2(full.left(), header.bottom()), full.max);
    let running = col_running();
    let jb = col_job_snapshot();
    let has_model = col_model().is_some();

    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::vertical().id_salt("col_scroll").auto_shrink([false, false]).show(ui, |ui| {
            let total = ui.available_width();
            let col = (total - 28.0).min(980.0);
            let pad = ((total - col) * 0.5).max(14.0);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(col);
                    ui.add_space(14.0);

                    // ---------- characters ----------
                    a_card(ui, |ui| {
                        a_h3(ui, tr("Characters", "الشخصيات"), tr("pick a character · pure NSFW sets generated with NoobAI / Illustrious", "اختر شخصية · مجموعات NSFW خالصة تُولَّد بـ NoobAI / Illustrious"));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            for (i, ch) in COL_CHARS.iter().enumerate() {
                                let sel = cur_idx == i;
                                let n_imgs = list_col_images(ch.slug).len();
                                let f = egui::Frame::default()
                                    .fill(if sel { rgb(30, 27, 23) } else { rgb(26, 28, 33) })
                                    .stroke(Stroke::new(1.0, if sel { c_accent_soft() } else { c_border() }))
                                    .corner_radius(12)
                                    .inner_margin(Margin::same(12));
                                let resp = f.show(ui, |ui| {
                                    ui.set_width(300.0);
                                    ui.horizontal(|ui| {
                                        ui.label(icon(if i == 0 { IC_SPARKLES } else { IC_ZAP }, 16.0, if sel { c_accent() } else { c_muted() }));
                                        ui.label(RichText::new(ch.name).font(FontId::new(14.5, FontFamily::Name(Arc::from("sans-medium")))).color(c_text()));
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(mono(format!("{n_imgs} {}", T(tr("images", "صورة"))), 10.0, c_dim()));
                                        });
                                    });
                                    ui.label(mono(T(ch.subtitle), 10.0, c_dim()));
                                });
                                let r = ui.interact(resp.response.rect, ui.id().with(("col_char", i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                                if r.clicked() && !running {
                                    app.col_char = i;
                                }
                            }
                        });
                    });
                    ui.add_space(12.0);

                    // ---------- import from the internet ----------
                    a_card(ui, |ui| {
                        let ch = &COL_CHARS[cur_idx];
                        a_h3(ui, &format!("{} — {}", T(tr("Import existing NSFW collection", "استيراد مجموعة NSFW جاهزة")), ch.name), tr("from the internet gallery (Danbooru · explicit) · adult fictional characters only", "من معرض الإنترنت (Danbooru · explicit) · شخصيات خيالية بالغة فقط"));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(mono(T(tr("How many pictures", "كم صورة")), 11.0, c_muted()));
                            for c in COL_COUNTS {
                                let sel = app.col_count == c;
                                if ui.add_enabled(!running, a_chip(format!("{c}"), sel)).clicked() {
                                    app.col_count = c;
                                }
                            }
                            ui.add_space(4.0);
                            let lbl = if is_ar() { format!("استيراد {} · {} صور من الإنترنت", ch.name, app.col_count) } else { format!("Import {} collection · {} pictures", ch.name, app.col_count) };
                            if ui.add_enabled(!running, a_button(lbl, true)).clicked() {
                                actions.push(Action::ColImport);
                            }
                        });
                        if running {
                            ui.add_space(6.0);
                            let frac = jb.prog.clamp(0.0, 1.0);
                            ui.add(egui::ProgressBar::new(frac).text(format!("{}  ·  {:.0}%", T(&jb.stage), frac * 100.0)).desired_width(ui.available_width()).animate(true));
                            ui.add_space(4.0);
                            if ui.add(a_button(T(tr("Stop", "إيقاف")), false)).clicked() {
                                actions.push(Action::ColStop);
                            }
                        }
                        if let Some(e) = &jb.err {
                            ui.add_space(2.0);
                            ui.label(RichText::new(T(e)).size(11.0).color(c_red()));
                        }
                        if !jb.note.is_empty() && !running {
                            ui.add_space(2.0);
                            ui.label(mono(T(&jb.note), 10.5, c_green()));
                        }
                        ui.add_space(2.0);
                        ui.label(mono(T(tr("Downloads existing NSFW art from the Danbooru public gallery for personal offline viewing (needs internet). Only adult fictional characters: loli / shota / child / young tags are always excluded. Artist rights remain with their authors.", "ينزّل صور NSFW موجودة من معرض Danbooru العام للاستخدام الشخصي بدون إنترنت (محتاج اتصال). شخصيات خيالية بالغة فقط: وسوم loli / shota / child / young مستبعدة دائمًا. حقوق الرسومات لأصحابها.")), 9.5, c_dim()));
                    });
                    ui.add_space(12.0);

                    // ---------- gallery ----------
                    let imgs = list_col_images(COL_CHARS[cur_idx].slug);
                    a_card(ui, |ui| {
                        a_h3(ui, &format!("{} · {}", COL_CHARS[cur_idx].name, T(tr("collection", "المجموعة"))), "");
                        if imgs.is_empty() {
                            ui.label(mono(T(tr("No pictures yet — press Generate collection above.", "لا توجد صور بعد — اضغط توليد المجموعة بالأعلى.")), 11.0, c_dim()));
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                                let cell_w = 222.0_f32;
                                let cell_h = 322.0_f32;
                                for path in imgs.iter().take(48) {
                                    let ps = path.to_string_lossy().to_string();
                                    ui.vertical(|ui| {
                                        ui.set_width(cell_w);
                                        if let Some(tex) = col_thumb(ctx, path, &mut app.col_tex) {
                                            if col_card_img(ui, &tex, Vec2::new(cell_w, cell_h)).clicked() {
                                                actions.push(Action::ColOpen(ps.clone()));
                                            }
                                        }
                                        ui.horizontal(|ui| {
                                            let pname = path.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                                            ui.label(mono(truncate_chars(&pname, 22), 9.5, c_dim()));
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                if ui.add_enabled(!running, a_button(T(tr("Delete", "حذف")), false)).clicked() {
                                                    actions.push(Action::ColDelete(ps.clone()));
                                                }
                                            });
                                        });
                                    });
                                }
                            });
                        }
                    });
                    ui.add_space(24.0);
                });
            });
        });
    });
}
