# FasterMilender (v4 — Viral Production & Expression Suite)

**Blender’a alternatif, 16 GB RAM / 2 GB VRAM Windows bilgisayarlar için tasarlanmış ultra-hafif Rust + Three.js 3D İngilizce Sessiz/SFX YouTube Shorts stüdyosu & 17 araçlı Claude Code MCP sunucusu.**

---

## Öne Çıkan Özellikler (v4)
- **2 GB VRAM Güvenli Mimari:** Shot-by-Shot `dispose()`, `4K -> 1K/512px` `.glb` doku sıkıştırma, `PMREMGenerator` (`RoomEnvironment`, ~1.5 MB), prosedürel 256×256 mikro-dokular (~2 MB), tek geçişli `pmndrs/postprocessing` (**half-res `DepthOfFieldEffect` Rack Focus (+3.5 MB)** + Bloom + Film Grain + dinamik `ChromaticAberrationEffect` + Vignette + ACES) + opsiyonel `N8AO halfRes` ve **boşta %0 GPU (On-Demand)** render.
- **Sessiz Oyunculuk, Yüz İfadeleri & 2-Kemik IK (0 MB VRAM):**
  - Yüz ifadeleri (`neutral`, `fear_wide`, `suspicious_squint`, `shock_gasp`, `relief`) — `LeftBrow`/`RightBrow`/`Jaw`/`Eye` ve harici ARKit `morphTargetInfluences` desteği.
  - Analitik 2-kemik dirsek menteşeli kol IK (`reach_target` ile `DoorHandle`, `MonitorCenter` gibi sahne düğümlerine uzanma).
  - Yay uzunluğu (arc-length) parametreli kavisli **Catmull-Rom `move.waypoints`** yürüyüş yolları & Zero Foot-Sliding.
- **Lens, Hava Olayları & Kamera Spline:**
  - `camera.bokeh` + `focus_target` -> `focus_target_end` (Rack Focus), `camera.keyframes` (`custom_spline`).
  - Deterministik `weather_events`: `lightning_flash` (çift çakım), `power_cut` (elektrik kesintisi), `emergency_strobe`.
  - Kapalı mekan **`CAMERA_OCCLUDED`** tespiti ve otomatik onarımı.
- **Viral Döngü & Yayın Kalitesinde Ses Mastering:**
  - `story.loop_seamless` (`LOOP_SEAM_MISMATCH` tespiti/onarımı, BGM fade-out atlama).
  - `story.master_audio`: otomatik BGM ducking (`volume='...':eval=frame`) + FFmpeg **`loudnorm=I=-14:TP=-1.0:LRA=11,aresample=44100`**, 3D uzamsal `pan`, kapı arkası `lowpass` ve oda `aecho`.
  - **6 presetli Rust PCM DSP SFX sentezleyici (`synthesize_sfx`):** `clock_ticking`, `heavy_breathing`, `metal_scrape`, `glass_shatter`, `fluorescent_buzz`, `sub_drop`.
- **6 Hazır Mekan + 6 İngilizce Şablon + 20 CC0 WAV SFX/BGM:**
  - `locked_basement`, `midnight_alley`, `last_elevator`, `abandoned_subway` (`loop_seamless: true`), `security_room` (`power_cut` + monitör titreme), `cabin_porch` (`lightning_flash` + kapı açılış).
- **Toplu Üretim, A/B Hook & Thumbnail:**
  - Smart GLB Normalizer (`import_and_normalize_glb` / `normalize-glb`: boy ölçekleme, `min_y = 0` zemine oturtma, XZ merkezleme, doku küçültme).
  - A/B açılış kancası üreticisi (`generate_hook_variants` / `fastermilender hooks`), yüksek kontrast `1080×1920` poster kapak (`render_thumbnail` / `fastermilender thumbnail`) ve `fastermilender batch`.

- **Gerçekçi Görünüm, Seslendirme & Altyazı:**
  - `real_day` ve `real_gold` atmosferleri: HDRI gökyüzü + güneş gölgesi, N8AO, bloom, AgX ve film tonu.
  - `import_voice` / `fastermilender voice`: seslendirmeyi ekler, kelime zamanlarını Whisper ile çıkarır, müziği sesin altında kısar. Kelime kelime altyazı (Montserrat 900) ve sarı vurgu kelimeleri.
  - Hızlı kamera hareketinde otomatik hareket bulanıklığı (`story.motion_blur`).
  - Elde alet: `prop` (`props/x.glb`) + `grip` (`carry`, `shoulder`, `dig`).
  - `tools/balaban-export`: kendi three.js setlerini ve karakterlerini `.glb` olarak dışa aktarma örneği. Yerel `BuilderGo/shorts` klasörünü bekler, setler bu depoda yoktur.

---

## Windows Kurulumu ve Çalıştırma

### Gereksinimler
- **Rust** (`rustup`), **Node.js 20+**, **FFmpeg** (`winget install Gyan.FFmpeg`)
- **Seslendirme için (isteğe bağlı):** Python 3 + `pip install faster-whisper`
- **Tauri v2 Windows:** WebView2 (Windows 11'de hazır) + Microsoft C++ Build Tools

### Hızlı Başlangıç (`build-windows.bat`)
```bat
build-windows.bat init      REM Örnek projeyi üret (3 karakter, 6 mekan, mocap pack, 20 WAV SFX/BGM, .mcp.json)
build-windows.bat dev       REM Rust bridge (:17420) + Vite Studio UI (:5173)
build-windows.bat release   REM fastermilender.exe CLI/MCP + FasterMilender.exe installer derle
```

---

## Claude Code MCP Suite (17 Araç)
Proje klasöründeki `.mcp.json`, Claude Code'u doğrudan `fastermilender mcp --project .` sunucusuna bağlar:
1. `get_story_schema` — Şema + tüm v4 presetler (`expressions`, `weather_events`, `sfx_synth_presets`, `custom_spline`)
2. `list_project_assets` — Karakter, mekan (6), mocap `.glb` ve `.wav` SFX/BGM (20+) envanteri
3. `validate_story` — Scene Doctor (9:16 frustum, Safe-Zone, spline ayak kayması, çarpışma, `UNKNOWN_STAGE_NODE`, `CAMERA_OCCLUDED`, `LOOP_SEAM_MISMATCH`, VRAM)
4. `auto_fix_story` — Ayak kayması, çarpışma, SFX taşması, kamera kadrajı, duvar içi kamera, döngü ek yeri ve doku otomatik onarımı
5. `upsert_shot` — `story.json` içine güvenli çekim ekleme/güncelleme
6. `delete_shot` — Çekim silme
7. `apply_story_template` — `locked_basement` | `midnight_alley` | `last_elevator` | `abandoned_subway` | `security_room` | `cabin_porch`
8. `inspect_glb` — `.glb` boyut/kemik/doku/`node_names`/VRAM analizi
9. `optimize_glb_textures` — Gömülü 4K/2K dokuları `1024px`/`512px`'e küçültme
10. `render_storyboard` — Canlı GPU'dan (kapalıysa CPU fallback) 3 sütunlu Safe-Zone çizgili `storyboard.png` + `exposure` raporu
11. `analyze_exposure` — Rec.709 storyboard pozlama/kontrast analizi
12. `synthesize_sfx` — 6 presetli parametrik PCM DSP `.wav` ses efekti üretimi
13. `import_and_normalize_glb` — Harici `.glb` karakter/mekan ölçekleme, zemine oturtma, merkezleme ve doku sıkıştırma
14. `generate_hook_variants` — İlk 2 sn için 3 otomatik onarımlı A/B açılış varyantı (`variants/`)
15. `render_thumbnail` — En yüksek gerilim anından `1080×1920` yüksek kontrast kapak görseli PNG
16. `render_video` — Canlı stüdyodan deterministik `1080x1920` H.264 + ducked BGM + 3D uzamsal SFX + `-14 LUFS` AAC `MP4`
17. `import_voice` — Seslendirme ekleme, kelime zamanlama ve metin karşılaştırması (`input`, `script`, `emphasis`)

## CLI Komutları
```bash
fastermilender init examples/the-locked-basement --title "The Locked Basement"
fastermilender assets examples/the-locked-basement
fastermilender check examples/the-locked-basement --json
fastermilender autofix examples/the-locked-basement
fastermilender template abandoned_subway examples/the-locked-basement
fastermilender inspect-glb examples/the-locked-basement/characters/marcus_humanoid.glb
fastermilender optimize-glb input_4k.glb --output optimized_1k.glb --max-dim 1024
fastermilender normalize-glb raw_mixamo.glb --output normalized.glb --target-height 1.75 --max-dim 1024
fastermilender synthesize-sfx metal_scrape --project examples/the-locked-basement --duration 1.2
fastermilender hooks examples/the-locked-basement
fastermilender thumbnail examples/the-locked-basement --out previews/thumbnail.png
fastermilender batch examples/the-locked-basement/variants --project examples/the-locked-basement
fastermilender voice voice.wav --project examples/the-locked-basement --script script.txt --emphasis moved,inside
fastermilender doctor
fastermilender render-fallback examples/the-locked-basement --out previews/storyboard.png
fastermilender check-exposure examples/the-locked-basement/previews/storyboard.png --shots 3
fastermilender serve examples/the-locked-basement --port 17420
fastermilender mcp --project examples/the-locked-basement
```
