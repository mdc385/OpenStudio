# Third-Party Notices

OpenStudio (the original application code, design, documentation and branding) is owned by
**themdc (mdc385 · Xoventic)** and licensed under the [Open Studio License 1.1](LICENSE).
OpenStudio depends on, includes, or downloads the following third-party components. Each component
remains the property of its respective authors and is governed by its own license. Nothing in the
Open Studio License claims ownership over these components.

## Bundled at build time (source/assets)

| Component | Use | License | Link |
|---|---|---|---|
| Rust standard library | Language runtime | MIT / Apache-2.0 | https://www.rust-lang.org |
| `eframe` / `egui` | Windowing + immediate-mode GUI | MIT / Apache-2.0 | https://github.com/emilk/egui |
| `wgpu` | Cross-platform GPU rendering | MIT / Apache-2.0 | https://wgpu.rs |
| `image` | PNG/JPEG decoding & encoding | MIT / Apache-2.0 | https://github.com/image-rs/image |
| `ureq` (+ `rustls`, `ring`, `webpki`) | HTTPS client for updates/downloads | MIT / Apache-2.0 (rustls: MIT/Apache-2.0/ISC) | https://github.com/algesten/ureq |
| `serde`, `serde_json` | Serialization | MIT / Apache-2.0 | https://serde.rs |
| `tungstenite` | WebSocket client (ComfyUI progress) | MIT / Apache-2.0 | https://github.com/snapview/tungstenite-rs |
| `unicode-bidi` | BiDi algorithm (EN/AR text) | MIT / Apache-2.0 | https://github.com/servo/unicode-bidi |
| `winresource` | Windows resource embedding | MIT | https://github.com/PolyMeilex/winresource |
| `jni` | JNI bindings (Android bridge) | MIT / Apache-2.0 | https://github.com/jni-rs/jni-rs |
| `android-activity` | NativeActivity integration | MIT / Apache-2.0 | https://github.com/rust-mobile/android-activity |
| IBM Plex Sans Arabic (`plex-ar-*.ttf`) | Arabic typography | SIL Open Font License 1.1 | https://github.com/IBM/plex |
| Inter (`inter400/500/600.ttf`) | Latin UI typography | SIL Open Font License 1.1 | https://rsms.me/inter |
| JetBrains Mono (`jbmono400/500.ttf`) | Monospace UI typography | SIL Open Font License 1.1 | https://www.jetbrains.com/lp/mono |
| Lucide icons (`lucide.ttf`) | Icon set | ISC License | https://lucide.dev |
| 7-Zip console `7zr.exe` (`windows/studio/assets/tools/7zr.exe`) | Extracts the ComfyUI runtime archive | LGPL-2.1 (with unRAR restriction notice in archive) | https://www.7-zip.org |

Exact dependency versions are pinned in `Cargo.lock` files inside each crate. A full inventory of
transitive crates and their license identifiers is available at any time via `cargo metadata` or
`cargo deny`/`cargo about`.

## Downloaded at the user's request (not distributed in this repository)

These are fetched by the OpenStudio application from their original publishers, on the user's
machine, at the user's request:

| Component | Purpose | License / terms | Link |
|---|---|---|---|
| ComfyUI (portable) + PyTorch + diffusers and dependencies | Local image generation runtime | GPL-3.0 (ComfyUI), BSD-3-Clause (PyTorch), Apache-2.0 (diffusers) and third-party packages | https://github.com/comfyanonymous/ComfyUI |
| Z-Image-Turbo 6B (GGUF, encoder, VAE) | Image model | Per publisher (Tongyi-MAI / Comfy-Org / unsloth on Hugging Face) | https://huggingface.co/Comfy-Org/Z-Image-Turbo |
| waiIllustriousSDXL v170 | Image model | Per publisher (LyliaEngine on Hugging Face) | https://huggingface.co/LyliaEngine/waiIllustriousSDXL_v170 |
| Sana-Sprint 0.6B | Image model (diffusers) | Per publisher (Efficient-Large-Model / NVIDIA) | https://huggingface.co/Efficient-Large-Model |
| NoobAI-XL v1.1 | Image model | Per publisher, including fair-ai/public-good-model license terms | https://huggingface.co/Laxhar/noobai-XL-1.1 |
| `llama.cpp` (llama-server) | Optional AI Studio runtime | MIT | https://github.com/ggml-org/llama.cpp |
| Huihui-Qwen3.5-4B-abliterated (GGUF, Q4_K_M) | Optional Prompt Director model | Apache-2.0 (model card on Hugging Face) | https://huggingface.co/mradermacher/Huihui-Qwen3.5-4B-abliterated-GGUF |
| Huihui-Qwen3-VL-4B-Instruct-abliterated (GGUF + mmproj) | Optional Vision researcher / judge model | Apache-2.0 (model card on Hugging Face) | https://huggingface.co/noctrex/Huihui-Qwen3-VL-4B-Instruct-abliterated-GGUF |
| LoRA files | Optional character/style adapters imported by the user | Per author (Civitai / Hugging Face) | — |

OpenStudio does not bundle any model weights, ComfyUI, Python/PyTorch, llama.cpp or assistant
models. Users are responsible for following the license terms of each downloaded component.

## Build-time tooling only (not redistributed)

| Tool | Use | License |
|---|---|---|
| Android SDK (`aapt2`, `d8`, `apksigner`, `zipalign`) | Builds/signs the APKs (CI or locally) | Apache-2.0 |
| Android NDK | Compiles native Rust libraries | Apache-2.0 / BSD-3-Clause |
| JDK 17 | Java compilation | GPL-2.0 with Classpath Exception |
| GitHub Actions runners | CI builds | GitHub Terms |
