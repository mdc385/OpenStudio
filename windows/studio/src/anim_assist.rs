// ====================================================================================================
// Animation studio — Wan 2.2 Anime NSFW 5B (3.0Pro LoRA) · local NSFW anime clips (text->video and
// picture->video). Lives in its own sidebar section under Library, with its own model files and
// runtime requirements (separate from the four image models). Uses the shared ComfyUI runtime.
// ====================================================================================================

const ANIM_LORA_FILE: &str = "NSFW-Anime-wan-5B_3.0Pro_lora_rank_128.safetensors";
const ANIM_BASE_FILE: &str = "Wan2.2-TI2V-5B-Q4_K_M.gguf";
const ANIM_TE_FILE: &str = "umt5_xxl_fp8_e4m3fn_scaled.safetensors";
const ANIM_VAE_FILE: &str = "wan2.2_vae.safetensors";
const ANIM_CLIP_FPS: f64 = 24.0;
const ANIM_MODEL_TITLE: &str = "Wan Anime NSFW 5B · 3.0Pro";
const ANIM_DURS: [u32; 4] = [2, 3, 4, 5];
/// Animation sizes: (label, hint, (width, height)) — official Wan 2.2 TI2V-5B resolutions.
const ANIM_SIZES: [(&str, &str, (u32, u32)); 3] = [("9:16 · 480p", "480×832", (480, 832)), ("9:16 · 720p", "704×1280", (704, 1280)), ("16:9 · 480p", "832×480", (832, 480))];

#[derive(Clone)]
struct AnimFileSpec {
    url: &'static str,
    rel: &'static str,
    size: u64,
    label: &'static str,
    note: &'static str,
}
fn anim_files() -> [AnimFileSpec; 4] {
    [
        AnimFileSpec {
            url: "https://huggingface.co/QuantStack/Wan2.2-TI2V-5B-GGUF/resolve/main/Wan2.2-TI2V-5B-Q4_K_M.gguf",
            rel: "diffusion_models/Wan2.2-TI2V-5B-Q4_K_M.gguf",
            size: 3_433_116_000,
            label: "Wan 2.2 TI2V-5B — diffusion model (GGUF Q4_K_M)",
            note: "text->video + picture->video · fits 8 GB VRAM with offload",
        },
        AnimFileSpec {
            url: "https://huggingface.co/Hobbidy/NSFW-Anime-wan-5B_3.0Pro_lora_rank_128/resolve/main/NSFW-Anime-wan-5B_3.0Pro_lora_rank_128.safetensors",
            rel: "loras/NSFW-Anime-wan-5B_3.0Pro_lora_rank_128.safetensors",
            size: 660_873_360,
            label: "NSFW Anime 3.0Pro — LoRA (adult anime fine-tune)",
            note: "injected into every animation · strongest NSFW anime style",
        },
        AnimFileSpec {
            url: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/text_encoders/umt5_xxl_fp8_e4m3fn_scaled.safetensors",
            rel: "text_encoders/umt5_xxl_fp8_e4m3fn_scaled.safetensors",
            size: 6_735_906_897,
            label: "UMT5-XXL — text encoder (Wan)",
            note: "understands English + Arabic prompts",
        },
        AnimFileSpec {
            url: "https://huggingface.co/Comfy-Org/Wan_2.2_ComfyUI_Repackaged/resolve/main/split_files/vae/wan2.2_vae.safetensors",
            rel: "vae/wan2.2_vae.safetensors",
            size: 1_409_400_960,
            label: "Wan 2.2 VAE — video decoder",
            note: "turns latents into video frames",
        },
    ]
}
fn anim_file_path(i: usize) -> PathBuf {
    let rel = anim_files()[i].rel;
    rel.split('/').fold(models_dir(), |p, seg| p.join(seg))
}
fn anim_file_present(i: usize) -> bool {
    let sp = &anim_files()[i];
    std::fs::metadata(anim_file_path(i)).map(|m| m.len() == sp.size).unwrap_or(false)
}
fn anim_missing() -> Vec<usize> {
    (0..4).filter(|&i| !anim_file_present(i)).collect()
}
fn anim_ready() -> bool {
    anim_missing().is_empty()
}
/// The NSFW Wan LoRA lives in models\loras too — never treat it as an image-model LoRA.
fn is_anim_lora_file(file: &str) -> bool {
    file.eq_ignore_ascii_case(ANIM_LORA_FILE)
}

// ------------------------------------------------------------------ animation model downloads
#[derive(Clone, Default)]
struct AnimDl {
    active: bool,
    done: u64,
    total: u64,
    err: Option<String>,
}
static ANIM_DLS: OnceLock<Mutex<Vec<AnimDl>>> = OnceLock::new();
fn anim_dls() -> &'static Mutex<Vec<AnimDl>> {
    ANIM_DLS.get_or_init(|| Mutex::new(vec![AnimDl::default(); anim_files().len()]))
}
fn anim_dl_snap(i: usize) -> AnimDl {
    anim_dls().lock().ok().and_then(|v| v.get(i).cloned()).unwrap_or_default()
}
fn anim_any_download() -> bool {
    anim_dls().lock().map(|v| v.iter().any(|d| d.active)).unwrap_or(false)
}
fn start_anim_download(i: usize) {
    if i >= 4 || anim_file_present(i) {
        return;
    }
    {
        let Ok(mut v) = anim_dls().lock() else { return };
        if v[i].active {
            return;
        }
        v[i] = AnimDl { active: true, done: 0, total: anim_files()[i].size, err: None };
    }
    if let Some(c) = MGR_CTX.get() {
        c.request_repaint();
    }
    thread::spawn(move || {
        let sp = anim_files()[i].clone();
        let dest = anim_file_path(i);
        let cb = |d: u64, t: u64| {
            if let Ok(mut v) = anim_dls().lock() {
                v[i].done = d;
                v[i].total = if t > 0 { t } else { sp.size };
            }
            if let Some(c) = MGR_CTX.get() {
                c.request_repaint_after(Duration::from_millis(200));
            }
        };
        let res = download_to(sp.url, &dest, &cb);
        let err = match res {
            Ok(()) if anim_file_present(i) => None,
            Ok(()) => {
                let _ = std::fs::remove_file(&dest);
                Some("downloaded file has the wrong size — try again".to_string())
            }
            Err(e) => Some(e),
        };
        if let Ok(mut v) = anim_dls().lock() {
            v[i].active = false;
            v[i].err = err;
            if anim_file_present(i) {
                v[i].done = sp.size;
                v[i].total = sp.size;
            }
        }
        if let Some(c) = MGR_CTX.get() {
            c.request_repaint();
        }
    });
}
fn remove_anim_file(i: usize) -> bool {
    if i >= 4 || anim_running() {
        return false;
    }
    let dest = anim_file_path(i);
    let _ = std::fs::remove_file(&dest);
    let mut part = dest.as_os_str().to_os_string();
    part.push(".part");
    let _ = std::fs::remove_file(PathBuf::from(part));
    if let Ok(mut v) = anim_dls().lock() {
        v[i] = AnimDl::default();
    }
    true
}

// ------------------------------------------------------------------ animation prompts / graph
fn anim_frames(secs: u32) -> u32 {
    secs.clamp(2, 5) * 24 + 1
}
fn anim_steps(mode: u8) -> u32 {
    // Wan 2.2 5B + 3.0Pro needs real steps: below ~20 steps it only produces noise/colour mush
    // (official Wan 2.2 5B template: 20 steps · CFG 5 · UniPC; 3.0Pro author: 40 steps)
    match mode {
        GEN_FAST => 20,
        GEN_HIGH => 40,
        _ => 30,
    }
}
/// Default Wan 2.2 negative (template) + English quality/anatomy/censorship guards.
fn anim_negative() -> &'static str {
    "色调艳丽, 过曝, 静态, 细节模糊不清, 字幕, 风格, 作品, 画作, 画面, 静止, 整体发灰, 最差质量, 低质量, JPEG压缩残留, 丑陋的, 残缺的, 多余的手指, 画得不好的手部, 画得不好的脸部, 畸形的, 毁容的, 形态畸形的肢体, 手指融合, 静止不动的画面, 杂乱的背景, 三条腿, 背景人很多, 倒着走, worst quality, low quality, blurry, jpeg artifacts, text, watermark, logo, signature, censored, mosaic censoring, bar censor, deformed, bad anatomy, bad hands, fused fingers, too many fingers, extra limbs, static image, still frame, slideshow, flicker"
}
/// Build the final positive prompt for the animation model from what the user wrote.
fn anim_positive(user: &str, has_image: bool) -> String {
    let mut s = user.trim().trim_end_matches(',').to_string();
    let motion_default = if has_image {
        "the character turns her head toward the camera and smiles, hair gently swaying, natural body movement, breathing softly, the camera slowly pushes in, lively smooth anime animation, high quality, detailed, vivid colors"
    } else {
        "anime style, turning her head and smiling, waving her hand, hair gently swaying, natural body movement, the camera slowly pushes in, lively smooth animation, high quality, detailed, vivid colors"
    };
    if s.is_empty() {
        s = motion_default.to_string();
    }
    let low = s.to_lowercase();
    if nsfw_cued(&s.to_lowercase()) && !low.contains("nsfw") && !low.contains("explicit") {
        s.push_str(", nsfw, explicit adult content, uncensored");
    }
    if !low.contains("anime") && !low.contains("animation") && !low.contains("style") {
        s.push_str(", anime style");
    }
    if !low.contains("high quality") && !low.contains("masterpiece") {
        s.push_str(", high quality, detailed, vivid colors");
    }
    if has_image {
        let l2 = s.to_lowercase();
        let has_motion_verb = ["turn", "walk", "run", "jump", "wave", "dance", "sway", "nod", "blink", "smile", "raise", "move", "moving", "motion", "camera", "zoom", "push", "pan", "swing", "wind", "hair"].iter().any(|k| l2.contains(k));
        if !has_motion_verb {
            s.push_str(", the character moves naturally, turns the head, hair and clothes gently sway, the camera slowly pushes in, lively smooth animation");
        } else if !l2.contains("smooth animation") {
            s.push_str(", lively smooth animation, natural movement");
        }
    }
    s
}
/// Minimal API-format ComfyUI graph for Wan 2.2 TI2V-5B (GGUF) + 3.0Pro NSFW LoRA.
/// With `start_name` the same graph is picture->video; without it, text->video.
fn build_anim_graph(p: &AnimParams, prefix: &str, start_name: Option<&str>) -> serde_json::Value {
    let mut g = serde_json::Map::new();
    g.insert("1".into(), json!({"class_type": "UnetLoaderGGUF", "inputs": {"unet_name": ANIM_BASE_FILE}}));
    g.insert("2".into(), json!({"class_type": "LoraLoaderModelOnly", "inputs": {"model": ["1", 0], "lora_name": ANIM_LORA_FILE, "strength_model": 1.0}}));
    g.insert("3".into(), json!({"class_type": "CLIPLoader", "inputs": {"clip_name": ANIM_TE_FILE, "type": "wan", "device": "default"}}));
    g.insert("4".into(), json!({"class_type": "VAELoader", "inputs": {"vae_name": ANIM_VAE_FILE}}));
    let pos = anim_positive(&p.prompt, start_name.is_some());
    g.insert("5".into(), json!({"class_type": "CLIPTextEncode", "inputs": {"text": pos, "clip": ["3", 0]}}));
    g.insert("6".into(), json!({"class_type": "CLIPTextEncode", "inputs": {"text": anim_negative(), "clip": ["3", 0]}}));
    g.insert("7".into(), json!({"class_type": "ModelSamplingSD3", "inputs": {"model": ["2", 0], "shift": 8.0}}));
    let mut lat = json!({"vae": ["4", 0], "width": p.width, "height": p.height, "length": p.length, "batch_size": 1});
    if let Some(name) = start_name {
        g.insert("8".into(), json!({"class_type": "LoadImage", "inputs": {"image": name}}));
        lat["start_image"] = json!(["8", 0]);
    }
    g.insert("9".into(), json!({"class_type": "Wan22ImageToVideoLatent", "inputs": lat}));
    g.insert("10".into(), json!({"class_type": "KSampler", "inputs": {"model": ["7", 0], "seed": p.seed, "steps": p.steps, "cfg": 5.0, "sampler_name": "uni_pc", "scheduler": "simple", "positive": ["5", 0], "negative": ["6", 0], "latent_image": ["9", 0], "denoise": 1.0}}));
    g.insert("11".into(), json!({"class_type": "VAEDecode", "inputs": {"samples": ["10", 0], "vae": ["4", 0]}}));
    // VP9/WebM: simple, reliable headless encoder in ComfyUI (plays in browsers, VLC, Windows, Android)
    g.insert("12".into(), json!({"class_type": "SaveWEBM", "inputs": {"images": ["11", 0], "filename_prefix": prefix, "codec": "vp9", "fps": p.fps, "crf": if p.mode == GEN_HIGH { 24 } else { 30 }}}));
    serde_json::Value::Object(g)
}

#[derive(Clone)]
struct AnimParams {
    prompt: String,
    start_image: Option<String>,
    width: u32,
    height: u32,
    length: u32,
    fps: f64,
    steps: u32,
    seed: u64,
    dur: u32,
    mode: u8,
}

// ------------------------------------------------------------------ animation job state
#[derive(Clone, Default)]
struct AnimJob {
    running: bool,
    stage: String,
    prog: f32,
    eta: Option<f32>,
    step: (u32, u32),
    err: Option<String>,
    note: String,
    done_ts: u64,
}
static ANIM_JOB: OnceLock<Mutex<AnimJob>> = OnceLock::new();
fn anim_job() -> &'static Mutex<AnimJob> {
    ANIM_JOB.get_or_init(|| Mutex::new(AnimJob::default()))
}
fn anim_job_snapshot() -> AnimJob {
    anim_job().lock().map(|j| j.clone()).unwrap_or_default()
}
fn anim_running() -> bool {
    anim_job().lock().map(|j| j.running).unwrap_or(false)
}
fn update_anim_job(f: impl FnOnce(&mut AnimJob)) {
    if let Ok(mut j) = anim_job().lock() {
        f(&mut j);
    }
    if let Some(c) = MGR_CTX.get() {
        c.request_repaint();
    }
}
fn anim_inputs_dir() -> PathBuf {
    data_dir().join("anim_inputs")
}
fn anim_clips_dir() -> PathBuf {
    library_dir().join("animations")
}

/// Copy a start picture into ComfyUI's input folder as PNG so LoadImage accepts it.
fn stage_anim_image(src: &str) -> Result<String, String> {
    let in_dir = data_dir().join("comfy_input");
    let _ = std::fs::create_dir_all(&in_dir);
    let bytes = std::fs::read(src).map_err(|e| format!("cannot read the start picture: {e}"))?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("cannot decode the start picture: {e}"))?;
    let name = format!("os_anim_in_{}.png", now_millis());
    img.save(in_dir.join(&name)).map_err(|e| format!("cannot stage the start picture: {e}"))?;
    Ok(name)
}

fn find_anim_output(tag: &str) -> Option<String> {
    let dir = data_dir().join("comfy_output").join("OpenStudio");
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(&dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if name.starts_with(tag) && (lower.ends_with(".webm") || lower.ends_with(".mp4") || lower.ends_with(".mov") || lower.ends_with(".mkv")) {
            let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().map(|(bt, _)| t > *bt).unwrap_or(true) {
                best = Some((t, e.path()));
            }
        }
    }
    best.map(|(_, p)| p.to_string_lossy().to_string())
}

/// Runs the animation workflow on ComfyUI and returns the path of the produced clip (in ComfyUI's
/// output folder). Model lock / VRAM ownership is handled by the caller.
fn run_anim_inner(p: &AnimParams, cb: &dyn Fn(&'static str, f32, Option<f32>, (u32, u32))) -> Result<String, String> {
    let t0 = Instant::now();
    let mut waited = 0u64;
    while !comfy_up(false) {
        if GEN_CANCEL.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        thread::sleep(Duration::from_secs(1));
        waited += 1;
        if waited > 480 {
            return Err("ComfyUI server is not reachable on 127.0.0.1:8188".to_string());
        }
    }
    cb("loading model", 0.02, None, (0, p.steps));
    let start_name: Option<String> = match &p.start_image {
        Some(src) => Some(stage_anim_image(src)?),
        None => None,
    };
    let tag = format!("anim_{}_{}", now_millis(), p.seed);
    let prefix = format!("OpenStudio/{tag}");
    let graph = build_anim_graph(p, &prefix, start_name.as_deref());
    let client_id = format!("open-studio-anim-{}-{}", now_millis(), p.seed);
    let ws_url = format!("ws://127.0.0.1:8188/ws?clientId={client_id}");
    let mut ws = match tungstenite::connect(&ws_url) {
        Ok((s, _)) => Some(s),
        Err(_) => None,
    };
    if let Some(s) = ws.as_mut() {
        if let tungstenite::stream::MaybeTlsStream::Plain(tcp) = s.get_mut() {
            let _ = tcp.set_read_timeout(Some(Duration::from_millis(60)));
        }
    }
    let a = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
    let resp = match a.post(&format!("{COMFY_URL}/prompt")).send_json(json!({"prompt": graph, "client_id": client_id})) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let detail: String = r.into_string().unwrap_or_default().chars().take(420).collect();
            return Err(format!("ComfyUI rejected the animation workflow (HTTP {code}): {detail}"));
        }
        Err(e) => return Err(format!("POST /prompt failed: {e}")),
    };
    let v: serde_json::Value = resp.into_json().map_err(|e| format!("bad /prompt response: {e}"))?;
    let pid = v.get("prompt_id").and_then(|x| x.as_str()).ok_or_else(|| format!("no prompt_id in response: {v}"))?.to_string();
    // the animation model now owns the GPU for the whole job
    vram_resident(VramOwnerKind::Animation, VRAM_BY_PC);
    cb("loading model", 0.04, None, (0, p.steps));

    let hist_a = agent(Duration::from_secs(20));
    let mut last_poll = Instant::now() - Duration::from_secs(5);
    let mut last_cb = Instant::now() - Duration::from_secs(2);
    let mut stage: &'static str = "loading model";
    let mut success_at: Option<Instant> = None;
    loop {
        if GEN_CANCEL.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        // ---- websocket progress ----
        if let Some(s) = ws.as_mut() {
            let mut dead = false;
            loop {
                match s.read() {
                    Ok(tungstenite::Message::Text(txt)) => {
                        if let Ok(j) = serde_json::from_str::<serde_json::Value>(&txt) {
                            let typ = j.get("type").and_then(|x| x.as_str()).unwrap_or("");
                            let data = j.get("data").cloned().unwrap_or(serde_json::Value::Null);
                            let pid_ok = data.get("prompt_id").and_then(|x| x.as_str()) == Some(pid.as_str());
                            if typ == "executing" && pid_ok {
                                if let Some(node) = data.get("node").and_then(|x| x.as_str()) {
                                    let stg: &'static str = match node {
                                        "10" => "sampling",
                                        "11" => "decoding video",
                                        "12" => "saving clip",
                                        _ => "loading model",
                                    };
                                    if stg != stage {
                                        stage = stg;
                                        let prog = match stage {
                                            "sampling" => 0.12,
                                            "decoding video" => 0.92,
                                            "saving clip" => 0.96,
                                            _ => 0.04,
                                        };
                                        cb(stage, prog, None, (0, p.steps));
                                    }
                                }
                            } else if typ == "progress_state" && pid_ok {
                                if let Some(nodes) = data.get("nodes").and_then(|x| x.as_object()) {
                                    if let Some(sn) = nodes.get("10") {
                                        let val = sn.get("value").and_then(|x| x.as_f64()).unwrap_or(0.0) as u32;
                                        let max = sn.get("max").and_then(|x| x.as_f64()).unwrap_or(p.steps as f64).max(1.0) as u32;
                                        if val > 0 || max > 1 {
                                            let val = val.min(max);
                                            let frac = (val as f32 / max as f32).clamp(0.0, 1.0);
                                            let elapsed = t0.elapsed().as_secs_f32();
                                            let eta = if val > 0 { Some(elapsed / val as f32 * (max.saturating_sub(val)) as f32) } else { None };
                                            stage = "sampling";
                                            cb("sampling", 0.12 + 0.78 * frac, eta, (val, max));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Ok(tungstenite::Message::Close(_)) => {
                        dead = true;
                        break;
                    }
                    Ok(_) => continue,
                    Err(tungstenite::Error::Io(ref e)) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => break,
                    Err(_) => {
                        dead = true;
                        break;
                    }
                }
            }
            if dead {
                ws = None;
            }
        }
        // ---- history poll ----
        if last_poll.elapsed() >= Duration::from_millis(650) {
            last_poll = Instant::now();
            if let Ok(r) = hist_a.get(&format!("{COMFY_URL}/history/{pid}")).call() {
                if let Ok(hv) = r.into_json::<serde_json::Value>() {
                    if let Some(entry) = hv.get(&pid) {
                        let st = entry.get("status").and_then(|s| s.get("status_str")).and_then(|s| s.as_str()).unwrap_or("");
                        if st == "error" {
                            let body = entry.get("status").map(|s| s.to_string()).unwrap_or_default();
                            return Err(format!("ComfyUI animation error: {}", body.chars().take(420).collect::<String>()));
                        }
                        if st == "success" {
                            if let Some(path) = find_anim_output(&tag) {
                                return Ok(path);
                            }
                            if success_at.is_none() {
                                success_at = Some(Instant::now());
                            } else if success_at.map(|t| t.elapsed().as_secs_f32() > 4.0).unwrap_or(false) {
                                return Err("ComfyUI finished but produced no clip file".into());
                            }
                            stage = "saving clip";
                        }
                    }
                }
            }
        }
        if last_cb.elapsed() >= Duration::from_millis(700) && success_at.is_none() {
            last_cb = Instant::now();
            let prog = match stage {
                "sampling" => 0.15,
                "decoding video" => 0.92,
                "saving clip" => 0.96,
                _ => 0.04,
            };
            cb(stage, prog, None, (0, p.steps));
        }
        if t0.elapsed().as_secs() > 2700 {
            return Err("animation timed out (45 min)".into());
        }
        thread::sleep(Duration::from_millis(80));
    }
}

/// Validate + start an animation job on a background thread. Errors are returned for toasts.
fn start_animation_job(input: &str, start_image: Option<String>, dur: u32, size_idx: u8, mode: u8, ctx: &egui::Context) -> Result<(), String> {
    if !anim_ready() {
        return Err(ms("Download the animation model files first (Animation -> Model files)", "نزّل ملفات نموذج الأنيميشن أولًا (الأنيميشن <- ملفات النموذج)"));
    }
    if !comfy_up(true) {
        return Err(ms("ComfyUI is not ready yet — it unlocks automatically when online", "ComfyUI غير جاهز بعد — يُفتح تلقائيًا عند الاتصال"));
    }
    if anim_running() {
        return Err(ms("An animation is already being generated", "يتم بالفعل إنشاء أنيميشن"));
    }
    if input.trim().is_empty() && start_image.is_none() {
        return Err(ms("Write a prompt or add a picture to animate", "اكتب وصفًا أو أضف صورة لتحريكها"));
    }
    if ACTIVE_GEN.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        let what = match vram_active() {
            Some((o, by)) if by == VRAM_BY_PHONE => format!("{} — {}", o.label(), tr("the phone is using the GPU", "الهاتف يستخدم الكارت")),
            Some((o, _)) => format!("{} — {}", o.label(), tr("wait for it to finish", "انتظر حتى ينتهي")),
            None => ms("PC is busy", "الحاسوب مشغول"),
        };
        return Err(what);
    }
    let (_, _, (w, h)) = ANIM_SIZES[(size_idx as usize).min(ANIM_SIZES.len() - 1)];
    let dur = dur.clamp(2, 5);
    let seed = new_seed();
    let p = AnimParams { prompt: input.trim().to_string(), start_image, width: w, height: h, length: anim_frames(dur), fps: ANIM_CLIP_FPS, steps: anim_steps(mode), seed, dur, mode };
    update_anim_job(|j| {
        *j = AnimJob { running: true, stage: ms("starting…", "جارٍ البدء…"), prog: 0.0, eta: None, step: (0, p.steps), err: None, note: String::new(), done_ts: 0 };
    });
    ctx.request_repaint();
    let ctx2 = ctx.clone();
    thread::spawn(move || {
        let t_job = Instant::now();
        GEN_CANCEL.store(false, Ordering::SeqCst);
        // free whatever sits idle in VRAM (and host-RAM caches) before the video model loads
        vram_prepare_switch(VramOwnerKind::Animation);
        let token = vram_begin(VramOwnerKind::Animation, VRAM_BY_PC);
        let cb_ctx = ctx2.clone();
        let cb = move |stage: &'static str, prog: f32, eta: Option<f32>, step: (u32, u32)| {
            update_anim_job(|j| {
                if j.running {
                    j.stage = match stage {
                        "loading model" => ms("loading model into VRAM…", "جارٍ تحميل النموذج إلى الذاكرة…"),
                        "sampling" => ms("generating frames…", "جارٍ توليد الإطارات…"),
                        "decoding video" => ms("decoding video…", "جارٍ فك ترميز الفيديو…"),
                        "saving clip" => ms("encoding & saving clip…", "جارٍ ترميز وحفظ المقطع…"),
                        _ => stage.to_string(),
                    };
                    j.prog = prog;
                    j.eta = eta;
                    j.step = step;
                }
            });
            cb_ctx.request_repaint();
        };
        let res = run_anim_inner(&p, &cb);
        let elapsed = t_job.elapsed().as_secs_f32();
        match res {
            Ok(raw) => {
                let _ = std::fs::create_dir_all(anim_clips_dir());
                let ts = now_millis();
                // ComfyUI saves a VP9 .webm; transcode it to a universal H.264 .mp4 (fall back to webm if it fails)
                let raw_path = PathBuf::from(&raw);
                let src_path = anim_transcode_mp4(&raw_path).unwrap_or_else(|| raw_path.clone());
                let ext = src_path.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_string();
                let dest = anim_clips_dir().join(format!("clip_{ts}.{ext}"));
                let saved = std::fs::copy(&src_path, &dest).map(|_| dest.clone()).or_else(|_| std::fs::rename(&src_path, &dest).map(|_| dest.clone()));
                if src_path != raw_path {
                    let _ = std::fs::remove_file(&raw_path);
                }
                match saved {
                    Ok(path) => {
                        let rec = json!({
                            "prompt": p.prompt,
                            "positive": anim_positive(&p.prompt, p.start_image.is_some()),
                            "seed": p.seed,
                            "width": p.width,
                            "height": p.height,
                            "frames": p.length,
                            "fps": p.fps,
                            "duration": p.dur,
                            "steps": p.steps,
                            "mode": gen_mode_short(p.mode),
                            "start_image": p.start_image.clone().unwrap_or_default(),
                            "model": ANIM_MODEL_TITLE,
                            "lora": ANIM_LORA_FILE,
                            "created": now_millis() as u64,
                            "secs": elapsed,
                            "image": path.to_string_lossy().to_string(),
                        });
                        let _ = std::fs::write(path.with_extension("json"), rec.to_string());
                        update_anim_job(|j| {
                            j.running = false;
                            j.prog = 1.0;
                            j.eta = Some(0.0);
                            j.stage = ms("clip saved", "تم حفظ المقطع");
                            j.note = path.to_string_lossy().to_string();
                            j.done_ts = now_millis() as u64;
                        });
                        if let Some(c) = MGR_CTX.get() {
                            c.request_repaint();
                        }
                    }
                    Err(e) => {
                        let msg = format!("{}: {e}", ms("could not save the clip", "تعذّر حفظ المقطع"));
                        update_anim_job(|j| {
                            j.running = false;
                            j.err = Some(msg);
                        });
                    }
                }
            }
            Err(e) => {
                let stopped = e == "stopped" || GEN_CANCEL.load(Ordering::SeqCst);
                update_anim_job(|j| {
                    j.running = false;
                    if stopped {
                        j.note = ms("stopped", "تم الإيقاف").to_string();
                        j.done_ts = now_millis() as u64;
                    } else {
                        j.err = Some(e);
                    }
                });
            }
        }
        vram_end(token);
        ACTIVE_GEN.store(false, Ordering::SeqCst);
        ctx2.request_repaint();
    });
    Ok(())
}

/// Convert the clip ComfyUI produced (VP9 WebM) into a universal H.264 MP4 using the runtime's
/// bundled Python + PyAV (libx264) — every player / phone / Windows opens MP4.
fn anim_transcode_mp4(src: &std::path::Path) -> Option<PathBuf> {
    let py = python_exe();
    if !py.is_file() {
        return None;
    }
    let dst = src.with_extension("mp4");
    let code = r#"import av, sys
src, dst = sys.argv[1], sys.argv[2]
inp = av.open(src); vs = inp.streams.video[0]
out = av.open(dst, "w")
st = out.add_stream("libx264", rate=vs.average_rate or 24)
st.width = vs.width; st.height = vs.height; st.pix_fmt = "yuv420p"; st.options = {"crf": "20", "preset": "medium"}
for frame in inp.decode(vs):
    frame = frame.reformat(width=st.width, height=st.height, format="yuv420p")
    for p in st.encode(frame): out.mux(p)
for p in st.encode(): out.mux(p)
out.close(); inp.close()"#;
    let ok = Command::new(&py)
        .args(["-c", code])
        .arg(src)
        .arg(&dst)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok && dst.is_file() && std::fs::metadata(&dst).map(|m| m.len() > 1000).unwrap_or(false) {
        Some(dst)
    } else {
        let _ = std::fs::remove_file(&dst);
        None
    }
}

// ------------------------------------------------------------------ start-picture import / clips list
/// Opens the native Windows "open file" dialog, keeps a PNG copy in data\anim_inputs and returns its path.
fn pick_anim_image_file() -> Option<String> {
    let ps = r#"Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = 'Choose a picture to animate'; $d.Filter = 'Images (*.png;*.jpg;*.jpeg;*.webp;*.bmp)|*.png;*.jpg;*.jpeg;*.webp;*.bmp'; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.Write($d.FileName) }"#;
    let out = Command::new("powershell").args(["-NoProfile", "-STA", "-Command", ps]).creation_flags(0x08000000).output().ok()?;
    let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if chosen.is_empty() || !PathBuf::from(&chosen).is_file() {
        return None;
    }
    let bytes = std::fs::read(&chosen).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let dir = anim_inputs_dir();
    let _ = std::fs::create_dir_all(&dir);
    let dest = dir.join(format!("start_{}.png", now_millis()));
    img.save(&dest).ok()?;
    Some(dest.to_string_lossy().to_string())
}
fn anim_thumb(ctx: &egui::Context, path: &str, cache: &mut Option<(String, egui::TextureHandle)>) -> Option<egui::TextureHandle> {
    if let Some((p, t)) = cache {
        if p == path {
            return Some(t.clone());
        }
    }
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let rgba = img.thumbnail(480, 480).to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let col = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
    let tex = ctx.load_texture(format!("anim_in_{w}_{h}"), col, egui::TextureOptions::LINEAR);
    *cache = Some((path.to_string(), tex.clone()));
    Some(tex)
}

#[derive(Clone)]
struct AnimClip {
    path: PathBuf,
    name: String,
    size: u64,
    meta: Option<serde_json::Value>,
}
fn list_anim_clips() -> Vec<AnimClip> {
    let mut out: Vec<(u64, AnimClip)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(anim_clips_dir()) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if !matches!(ext.as_str(), "webm" | "mp4" | "mov" | "mkv") {
                continue;
            }
            let md = e.metadata().ok();
            let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
            let meta = std::fs::read_to_string(p.with_extension("json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
            let name = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            out.push((modified, AnimClip { path: p, name, size, meta }));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|(_, c)| c).collect()
}
fn open_path_default(path: &str) {
    let _ = Command::new("cmd").args(["/C", "start", "", path]).creation_flags(0x08000000).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}
fn show_in_folder(path: &str) {
    let _ = Command::new("explorer.exe").arg(format!("/select,{path}")).spawn();
}

// ------------------------------------------------------------------ animation view UI
fn a_button(label: String, primary: bool) -> egui::Button<'static> {
    let col = if primary { rgb(20, 14, 6) } else { c_text() };
    egui::Button::new(RichText::new(label).font(FontId::new(11.5, FontFamily::Name(Arc::from("mono-medium")))).color(col))
        .fill(if primary { c_accent() } else { rgb(30, 33, 38) })
        .stroke(Stroke::new(1.0, if primary { c_accent() } else { c_border_hi() }))
        .corner_radius(8)
        .min_size(Vec2::new(0.0, 28.0))
}
fn a_chip(label: String, selected: bool) -> egui::Button<'static> {
    egui::Button::new(RichText::new(label).font(FontId::new(11.5, FontFamily::Monospace)).color(if selected { c_accent() } else { c_text() }))
        .fill(if selected { rgb(46, 36, 24) } else { rgb(28, 30, 35) })
        .stroke(Stroke::new(1.0, if selected { c_accent_soft() } else { c_border_hi() }))
        .corner_radius(8)
        .min_size(Vec2::new(0.0, 26.0))
}
fn a_card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::default().fill(rgb(20, 22, 26)).stroke(Stroke::new(1.0, c_border())).corner_radius(14).inner_margin(Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}
fn a_h3(ui: &mut egui::Ui, title: &str, sub: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new(T(title)).font(FontId::new(14.5, FontFamily::Name(Arc::from("sans-medium")))).color(c_text()));
        if !sub.is_empty() {
            ui.label(mono(T(sub), 10.5, c_dim()));
        }
    });
    ui.add_space(6.0);
}

fn draw_anim_view(app: &mut StudioApp, ui: &mut egui::Ui, actions: &mut Vec<Action>, ctx: &egui::Context) {
    let rtl = is_ar();
    let full = ui.max_rect();
    ui.painter().rect_filled(full, CornerRadius::same(0), c_bg());
    let pad_x = 22.0_f32;
    let header_h = 68.0_f32;
    let header = Rect::from_min_max(full.min, egui::pos2(full.right(), full.top() + header_h));
    let p = ui.painter().clone();
    let title = T(tr("Animation", "الأنيميشن"));
    let sub_raw = format!("{} · {}", ANIM_MODEL_TITLE, tr("NSFW anime clips for adults · 2–5 s · generated locally on your GPU", "مقاطع أنمي NSFW للبالغين · 2–5 ثوانٍ · تُنشأ محليًا على كارت الشاشة"));
    let sub = T(&sub_raw);
    if rtl {
        p.text(egui::pos2(header.right() - pad_x, header.top() + 25.0), Align2::RIGHT_CENTER, title, FontId::new(20.0, FontFamily::Proportional), c_text());
        p.text(egui::pos2(header.right() - pad_x, header.top() + 47.0), Align2::RIGHT_CENTER, sub, FontId::new(11.0, FontFamily::Monospace), c_dim());
    } else {
        p.text(egui::pos2(header.left() + pad_x, header.top() + 25.0), Align2::LEFT_CENTER, title, FontId::new(20.0, FontFamily::Proportional), c_text());
        p.text(egui::pos2(header.left() + pad_x, header.top() + 47.0), Align2::LEFT_CENTER, sub, FontId::new(11.0, FontFamily::Monospace), c_dim());
    }
    // open clips folder (reading end)
    let of_lbl = T(tr("Open clips folder", "مجلد المقاطع"));
    let of_sz = pill_size(ui, Some(IC_FOLDER_OPEN), &of_lbl, 32.0);
    let of_w = of_sz.x;
    let of_rect = Rect::from_min_size(egui::pos2(if rtl { header.left() + pad_x } else { header.right() - pad_x - of_w }, header.top() + 18.0), Vec2::new(of_w, 32.0));
    if pill_button(ui, of_rect, "anim_open_folder", Some(IC_FOLDER_OPEN), &of_lbl, false).clicked() {
        actions.push(Action::AnimOpenFolder);
    }

    let body = Rect::from_min_max(egui::pos2(full.left(), header.bottom()), full.max);
    let running = anim_running();
    let jb = anim_job_snapshot();
    let files_ok = anim_ready();
    let busy_dl = anim_any_download();

    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::vertical().id_salt("anim_scroll").auto_shrink([false, false]).show(ui, |ui| {
            let total = ui.available_width();
            let col = (total - 28.0).min(980.0);
            let pad = ((total - col) * 0.5).max(14.0);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(col);
                    ui.add_space(14.0);

                    // ---------- 1) model files / runtime ----------
                    a_card(ui, |ui| {
                        a_h3(ui, tr("Model files", "ملفات النموذج"), tr("Wan 2.2 5B GGUF + NSFW Anime 3.0Pro LoRA + UMT5 text encoder + VAE · ~12.2 GB", "Wan 2.2 5B GGUF + LoRA NSFW Anime 3.0Pro + مشفّر النص UMT5 + VAE · ~12.2 GB"));
                        let specs = anim_files();
                        for (i, sp) in specs.iter().enumerate() {
                            let present = anim_file_present(i);
                            let dl = anim_dl_snap(i);
                            egui::Frame::default().fill(rgb(26, 28, 33)).stroke(Stroke::new(1.0, c_border())).corner_radius(10).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    ui.label(mono(if present { "●" } else { "○" }, 12.0, if present { c_green() } else { c_dim() }));
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(T(sp.label)).size(12.0).color(c_text()));
                                        ui.label(mono(format!("{:.2} GB · {}", sp.size as f64 / 1_000_000_000.0, T(sp.note)), 10.0, c_dim()));
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if present {
                                            if ui.add_enabled(!running, a_button(T(tr("Remove", "حذف")), false)).clicked() {
                                                actions.push(Action::AnimRemove(i));
                                            }
                                        } else if dl.active {
                                            let frac = if dl.total > 0 { (dl.done as f32 / dl.total as f32).clamp(0.0, 1.0) } else { 0.0 };
                                            let txt = format!("{:.0}% · {:.2}/{:.2} GB", frac * 100.0, dl.done as f64 / 1e9, dl.total.max(1) as f64 / 1e9);
                                            ui.add(egui::ProgressBar::new(frac).desired_width(170.0).text(txt));
                                        } else if ui.add(a_button(T(tr("Download", "تنزيل")), true)).clicked() {
                                            actions.push(Action::AnimDownload(i));
                                        }
                                    });
                                });
                                if !present && !dl.active {
                                    if let Some(e) = &dl.err {
                                        ui.label(RichText::new(T(e)).size(10.5).color(c_red()));
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                        ui.horizontal_wrapped(|ui| {
                            if !files_ok {
                                if ui.add_enabled(!busy_dl, a_button(T(tr("Download all files", "تنزيل كل الملفات")), true)).clicked() {
                                    actions.push(Action::AnimDownloadAll);
                                }
                                if busy_dl {
                                    ui.label(mono(T(tr("downloading… downloads resume automatically if interrupted", "جارٍ التنزيل… يكمل تلقائيًا إذا انقطع")), 10.5, c_muted()));
                                } else {
                                    ui.label(mono(T(tr("Stored in models\\ : diffusion_models · loras · text_encoders · vae", "تُحفظ في models\\ : diffusion_models · loras · text_encoders · vae")), 10.0, c_dim()));
                                }
                            } else {
                                ui.label(mono(T(tr("● Animation model ready — the NSFW 3.0Pro LoRA is injected into every clip", "● نموذج الأنيميشن جاهز — تُحقن LoRA 3.0Pro في كل مقطع")), 10.5, c_green()));
                            }
                        });
                    });
                    ui.add_space(12.0);

                    // ---------- 2) create ----------
                    a_card(ui, |ui| {
                        a_h3(ui, tr("Create an animation", "إنشاء أنيميشن"), tr("NSFW anime clips · adults only · text -> video or picture -> video", "مقاطع أنمي NSFW · للبالغين فقط · نص <- فيديو أو صورة <- فيديو"));
                        // prompt
                        let mut edit = egui::TextEdit::multiline(&mut app.input)
                            .frame(egui::Frame::default().fill(rgb(15, 17, 20)).stroke(Stroke::new(1.0, if app.composer_focus { rgb(104, 80, 48) } else { c_border_hi() })).corner_radius(10).inner_margin(Margin::same(10)))
                            .hint_text(RichText::new(T(tr("Describe the scene and the motion… e.g. she slowly turns around and smiles, hair swaying, camera pushes in", "صف المشهد والحركة… مثال: تستدير ببطء وتبتسم، شعرها يتحرك، الكاميرا تقترب"))).font(FontId::new(13.5, FontFamily::Proportional)).color(rgb(110, 114, 122)))
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .font(FontId::new(13.5, FontFamily::Proportional));
                        if rtl {
                            edit = edit.horizontal_align(egui::Align::RIGHT);
                        }
                        let er = ui.add(edit);
                        app.composer_focus = er.has_focus();
                        if er.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift) {
                            app.input = app.input.trim_end_matches('\n').trim_end_matches('\r').to_string();
                            if !running && files_ok && app.comfy_up && !gen_busy_any() {
                                actions.push(Action::AnimGenerate);
                            }
                        }
                        ui.add_space(6.0);

                        // start picture
                        egui::Frame::default().fill(rgb(26, 28, 33)).stroke(Stroke::new(1.0, c_border())).corner_radius(10).inner_margin(Margin::same(10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                if let Some(path) = app.anim_input.clone() {
                                    if let Some(tex) = anim_thumb(ctx, &path, &mut app.anim_input_tex) {
                                        let (r, _) = ui.allocate_exact_size(Vec2::new(64.0, 64.0), egui::Sense::hover());
                                        let side = r.width().min(r.height());
                                        let ir = Rect::from_center_size(r.center(), Vec2::splat(side));
                                        egui::Image::new(egui::load::SizedTexture::new(tex.id(), ir.size())).corner_radius(8).paint_at(ui, ir);
                                    }
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(T(tr("Start picture attached — picture -> video", "صورة البداية مرفقة — صورة <- فيديو"))).size(12.0).color(c_text()));
                                        ui.label(mono(T(&truncate_chars(&path, 56)), 10.0, c_dim()));
                                        ui.add_space(3.0);
                                        ui.horizontal(|ui| {
                                            if ui.add_enabled(!running, a_button(T(tr("Change picture", "تغيير الصورة")), false)).clicked() {
                                                actions.push(Action::AnimPickImage { open_view: false });
                                            }
                                            if ui.add_enabled(!running, a_button(T(tr("Remove picture", "إزالة الصورة")), false)).clicked() {
                                                actions.push(Action::AnimClearImage);
                                            }
                                        });
                                    });
                                } else {
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(T(tr("No start picture — the clip will be generated from the text prompt only (text -> video).", "لا توجد صورة بداية — سيُنشأ المقطع من الوصف فقط (نص <- فيديو)."))).size(12.0).color(c_muted()));
                                        ui.label(mono(T(tr("Add a picture to animate it (picture -> video). The + button in the prompt bar imports one too.", "أضف صورة لتحريكها (صورة <- فيديو). زر + في شريط الأمر يستورد صورة أيضًا.")), 10.0, c_dim()));
                                        ui.add_space(4.0);
                                        if ui.add_enabled(!running, a_button(T(tr("+ Add a picture", "+ إضافة صورة")), false)).clicked() {
                                            actions.push(Action::AnimPickImage { open_view: false });
                                        }
                                    });
                                }
                            });
                        });
                        ui.add_space(8.0);

                        // duration chips
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(mono(T(tr("Duration", "المدة")), 11.0, c_muted()));
                            for secs in ANIM_DURS {
                                let sel = app.anim_dur == secs;
                                let lbl = if is_ar() { format!("{secs} ث") } else { format!("{secs}s") };
                                if ui.add_enabled(!running, a_chip(lbl, sel)).clicked() {
                                    app.anim_dur = secs;
                                }
                            }
                            ui.label(mono(T(&format!("· {} {}", tr("frames", "إطار"), anim_frames(app.anim_dur))), 10.0, c_dim()));
                        });
                        ui.add_space(4.0);
                        // size chips + speed chips
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(mono(T(tr("Size", "المقاس")), 11.0, c_muted()));
                            for (i, (lbl, hint, _)) in ANIM_SIZES.iter().enumerate() {
                                let sel = app.anim_size_idx as usize == i;
                                if ui.add_enabled(!running, a_chip(format!("{} · {}", lbl, hint), sel)).clicked() {
                                    app.anim_size_idx = i as u8;
                                }
                            }
                            ui.add_space(4.0);
                            ui.label(mono(T(tr("Speed", "السرعة")), 11.0, c_muted()));
                            for m in [GEN_FAST, GEN_NORMAL, GEN_HIGH] {
                                let sel = app.gen_mode == m;
                                let mlbl = match m {
                                    GEN_FAST => T(tr("Fast", "سريع")),
                                    GEN_HIGH => T(tr("High quality", "جودة عالية")),
                                    _ => T(tr("Normal", "عادي")),
                                };
                                let lbl = format!("{} · {} {}", mlbl, anim_steps(m), T(tr("steps", "خطوة")));
                                if ui.add_enabled(!running, a_chip(lbl, sel)).clicked() {
                                    app.gen_mode = m;
                                    GEN_MODE.store(m, Ordering::Relaxed);
                                    save_ui_prefs();
                                }
                            }
                        });
                        ui.add_space(8.0);

                        // progress / generate
                        if running {
                            let frac = jb.prog.clamp(0.0, 1.0);
                            let st = T(&jb.stage);
                            let txt = if jb.stage == "sampling" && jb.step.1 > 0 {
                                format!("{}  ·  {}/{}  ·  {:.0}%", st, jb.step.0, jb.step.1, frac * 100.0)
                            } else {
                                format!("{}  ·  {:.0}%", st, frac * 100.0)
                            };
                            ui.add(egui::ProgressBar::new(frac).text(txt).desired_width(ui.available_width()).animate(true));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if let Some(eta) = jb.eta {
                                    let et = if is_ar() { format!("الوقت المتبقي ~ {:.0} ث", eta) } else { format!("ETA ~ {:.0}s", eta) };
                                    ui.label(mono(et, 10.5, c_muted()));
                                }
                                if ui.add(a_button(T(tr("Stop animation", "إيقاف الأنيميشن")), false)).clicked() {
                                    actions.push(Action::StopAny);
                                }
                            });
                        } else {
                            let can = files_ok && app.comfy_up && !gen_busy_any() && (app.anim_input.is_some() || !app.input.trim().is_empty());
                            let idx = (app.anim_size_idx as usize).min(ANIM_SIZES.len() - 1);
                            let lbl = if files_ok {
                                if is_ar() {
                                    format!("إنشاء الأنيميشن  ·  {} ث  ·  {}", app.anim_dur, ANIM_SIZES[idx].0)
                                } else {
                                    format!("Generate animation  ·  {}s  ·  {}", app.anim_dur, ANIM_SIZES[idx].0)
                                }
                            } else {
                                T(tr("Download the model files first", "نزّل ملفات النموذج أولًا")).to_string()
                            };
                            if ui.add_enabled(can, a_button(lbl, true)).clicked() {
                                actions.push(Action::AnimGenerate);
                            }
                            if !files_ok {
                                ui.label(mono(T(tr("The animation model needs ~12.2 GB — download the files in the Model files card above.", "نموذج الأنيميشن يحتاج ~12.2 GB — نزّل الملفات من بطاقة ملفات النموذج بالأعلى.")), 10.5, c_amber()));
                            } else if !app.comfy_up {
                                ui.label(mono(T(tr("ComfyUI is not ready yet — it unlocks automatically when online.", "ComfyUI غير جاهز بعد — يُفتح تلقائيًا عند الاتصال.")), 10.5, c_amber()));
                            } else if gen_busy_any() {
                                ui.label(mono(T(tr("Another job is using the GPU right now — wait for it to finish.", "هناك مهمة أخرى تستخدم الكارت الآن — انتظر حتى تنتهي.")), 10.5, c_amber()));
                            } else if !can {
                                ui.label(mono(T(tr("Write a prompt or add a picture to animate.", "اكتب وصفًا أو أضف صورة لتحريكها.")), 10.5, c_dim()));
                            }
                        }
                        if let Some(e) = &jb.err {
                            ui.add_space(2.0);
                            ui.label(RichText::new(T(e)).size(11.0).color(c_red()));
                        }
                        if !jb.note.is_empty() && jb.done_ts > 0 {
                            ui.add_space(2.0);
                            ui.label(mono(T(&format!("{}  ·  {}", tr("last result", "آخر نتيجة"), truncate_chars(&jb.note, 70))), 10.5, c_green()));
                        }
                        ui.add_space(2.0);
                        ui.label(mono(T(tr("Tip: use English prompts and describe the MOTION (who moves, how, and camera motion). Fast = 20 steps, Normal = 30, High = 40; fewer steps give noise, and picture→video needs 3–5 s + 30+ steps for visible movement. Clips save as .mp4 in Pictures\\Library\\animations (2–6 min per 2 s clip on this GPU).", "ملاحظة: اكتب الأمر بالإنجليزية وصفًا للحركة (مين بيتحرك وإزاي وحركة الكاميرا). سريع = 20 خطوة، عادي = 30، جودة عالية = 40؛ خطوات أقل بتطلع ضجيج، والصورة ← فيديو محتاجة 3–5 ث + 30 خطوة عشان الحركة تبان. تُحفظ المقاطع .mp4 في Pictures\\Library\\animations (2–6 دقائق لكل 2 ث على الكارت ده).")), 9.5, c_dim()));
                    });
                    ui.add_space(12.0);

                    // ---------- 3) clips ----------
                    a_card(ui, |ui| {
                        a_h3(ui, tr("My animation clips", "مقاطع الأنيميشن"), tr("saved in Pictures\\Library\\animations", "محفوظة في Pictures\\Library\\animations"));
                        let clips = list_anim_clips();
                        if clips.is_empty() {
                            ui.label(mono(T(tr("No clips yet — your generated animations will appear here.", "لا توجد مقاطع بعد — ستظهر المقاطع التي تنشئها هنا.")), 11.0, c_dim()));
                        }
                        for c in clips.iter().take(40) {
                            egui::Frame::default().fill(rgb(26, 28, 33)).stroke(Stroke::new(1.0, c_border())).corner_radius(10).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    ui.label(icon(IC_CLAPPERBOARD, 14.0, c_accent()));
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(c.name.clone()).size(11.5).color(c_text()));
                                        let meta_txt = match &c.meta {
                                            Some(m) => format!(
                                                "{}s · {}×{} · {} {}fps · seed {} · {:.1} MB",
                                                m.get("duration").and_then(|x| x.as_u64()).unwrap_or(0),
                                                m.get("width").and_then(|x| x.as_u64()).unwrap_or(0),
                                                m.get("height").and_then(|x| x.as_u64()).unwrap_or(0),
                                                m.get("frames").and_then(|x| x.as_u64()).unwrap_or(0),
                                                m.get("fps").and_then(|x| x.as_f64()).unwrap_or(24.0),
                                                m.get("seed").and_then(|x| x.as_u64()).unwrap_or(0),
                                                c.size as f64 / 1e6
                                            ),
                                            None => format!("{:.1} MB", c.size as f64 / 1e6),
                                        };
                                        ui.label(mono(meta_txt, 10.0, c_dim()));
                                        if let Some(m) = &c.meta {
                                            if let Some(pr) = m.get("prompt").and_then(|x| x.as_str()) {
                                                if !pr.is_empty() {
                                                    ui.label(RichText::new(T(&truncate_chars(pr, 70))).size(10.5).color(c_muted()));
                                                }
                                            }
                                        }
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.add(a_button(T(tr("Delete", "حذف")), false)).clicked() {
                                            actions.push(Action::AnimDeleteClip(c.path.to_string_lossy().to_string()));
                                        }
                                        if ui.add(a_button(T(tr("Folder", "المجلد")), false)).clicked() {
                                            actions.push(Action::AnimShowClip(c.path.to_string_lossy().to_string()));
                                        }
                                        if ui.add(a_button(T(tr("Play", "تشغيل")), true)).clicked() {
                                            actions.push(Action::AnimPlayClip(c.path.to_string_lossy().to_string()));
                                        }
                                    });
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
                    ui.add_space(24.0);
                });
            });
        });
    });
}
