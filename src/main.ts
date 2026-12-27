import './style.css';
import { exportStoryboardPng, exportThumbnailPng, exportVideoMp4 } from './engine/DeterministicExporter';
import { SceneEngine } from './engine/SceneEngine';
import { computeAutoFootstepTimes, getTotalDuration, mapGlobalTimeToShot } from './engine/timeline';
import type { BridgeHealth, CameraControlMode, DoctorReport, PostFxMode, Shot, Story } from './types';

const isTauri = '__TAURI_INTERNALS__' in window;
const BRIDGE_BASE = isTauri ? 'http://127.0.0.1:17420' : '';

const els = {
  storyTitle: document.getElementById('story-title')!,
  templateSelect: document.getElementById('template-select') as HTMLSelectElement,
  btnCamMode: document.getElementById('btn-cam-mode') as HTMLButtonElement,
  bridgePill: document.getElementById('bridge-pill')!,
  encoderPill: document.getElementById('encoder-pill')!,
  idlePill: document.getElementById('idle-pill')!,
  vramBarFill: document.getElementById('vram-bar-fill') as HTMLDivElement,
  vramValue: document.getElementById('vram-value')!,
  gpuMemInfo: document.getElementById('gpu-mem-info')!,
  postfxSelect: document.getElementById('postfx-select') as HTMLSelectElement,
  btnAddShot: document.getElementById('btn-add-shot') as HTMLButtonElement,
  shotsList: document.getElementById('shots-list')!,
  importCategory: document.getElementById('import-category') as HTMLSelectElement,
  fileImportGlb: document.getElementById('file-import-glb') as HTMLInputElement,
  castList: document.getElementById('cast-list')!,
  btnPlay: document.getElementById('btn-play') as HTMLButtonElement,
  timeReadout: document.getElementById('time-readout')!,
  chkSafeZones: document.getElementById('chk-safe-zones') as HTMLInputElement,
  chkAudio: document.getElementById('chk-audio') as HTMLInputElement,
  canvas: document.getElementById('stage-canvas') as HTMLCanvasElement,
  insDuration: document.getElementById('ins-duration') as HTMLInputElement,
  insFov: document.getElementById('ins-fov') as HTMLInputElement,
  insCamera: document.getElementById('ins-camera') as HTMLSelectElement,
  insAtmo: document.getElementById('ins-atmo') as HTMLSelectElement,
  insParticles: document.getElementById('ins-particles') as HTMLSelectElement,
  insShake: document.getElementById('ins-shake') as HTMLInputElement,
  insAnim: document.getElementById('ins-anim') as HTMLSelectElement,
  insProp: document.getElementById('ins-prop') as HTMLSelectElement,
  insTransition: document.getElementById('ins-transition') as HTMLSelectElement,
  insFootsteps: document.getElementById('ins-footsteps') as HTMLSelectElement,
  insExpression: document.getElementById('ins-expression') as HTMLSelectElement,
  insBokeh: document.getElementById('ins-bokeh') as HTMLInputElement,
  insCaption: document.getElementById('ins-caption') as HTMLInputElement,
  insSubtext: document.getElementById('ins-subtext') as HTMLInputElement,
  insBeams: document.getElementById('ins-beams') as HTMLInputElement,
  insLoop: document.getElementById('ins-loop') as HTMLInputElement,
  btnSaveShot: document.getElementById('btn-save-shot') as HTMLButtonElement,
  btnAutofix: document.getElementById('btn-autofix') as HTMLButtonElement,
  btnStoryboard: document.getElementById('btn-storyboard') as HTMLButtonElement,
  btnThumbnail: document.getElementById('btn-thumbnail') as HTMLButtonElement,
  btnExportMp4: document.getElementById('btn-export-mp4') as HTMLButtonElement,
  exportProgress: document.getElementById('export-progress')!,
  exportBarFill: document.getElementById('export-bar-fill') as HTMLDivElement,
  exportStatus: document.getElementById('export-status')!,
  actionLog: document.getElementById('action-log')!,
  doctorSummary: document.getElementById('doctor-summary')!,
  doctorIssues: document.getElementById('doctor-issues')!,
  scrubber: document.getElementById('scrubber') as HTMLInputElement,
  timelineTrack: document.getElementById('timeline-track')!,
};

const engine = new SceneEngine(els.canvas, `${BRIDGE_BASE}/project`);
let currentStory: Story | null = null;
let currentTime = 0;
let activeShotIdx = -1;
let cameraMode: CameraControlMode = 'director';
let playing = false;
let playRaf: number | null = null;
let lastPerf = 0;
let lastTriggeredSfx = new Set<string>();
const audioCache = new Map<string, AudioBuffer>();
let audioCtx: AudioContext | null = null;
let activeBgmNode: AudioBufferSourceNode | null = null;
let activeVoiceNode: AudioBufferSourceNode | null = null;

function setLog(msg: string): void {
  els.actionLog.textContent = msg;
}

// Right-panel tab switching
document.querySelectorAll<HTMLButtonElement>('.tab-btn').forEach((btn) => {
  btn.onclick = () => {
    const target = btn.dataset.tab!;
    document.querySelectorAll('.tab-btn').forEach((b) => b.classList.toggle('active', b === btn));
    document.querySelectorAll('.tab-pane').forEach((p) => p.classList.toggle('hidden', p.id !== `tab-${target}`));
  };
});

// Bidirectional drag persistence: dragging an actor in Free Orbit saves straight to story.json!
engine.onActorMoved = (actorId, newPos) => {
  if (!currentStory || activeShotIdx < 0) return;
  const shot = currentStory.shots[activeShotIdx];
  const act = shot?.actors[actorId];
  if (!act) return;
  if (act.move) {
    act.move.from = [...newPos];
  } else {
    act.pos = [...newPos];
  }
  setLog(`Moved ${actorId} -> [${newPos[0]}, 0, ${newPos[2]}] (saving to story.json...)`);
  void saveStory(currentStory);
};

function populateInspector(shot: Shot): void {
  els.insDuration.value = String(shot.duration);
  els.insFov.value = String(shot.camera.fov);
  els.insCamera.value = shot.camera.preset;
  els.insAtmo.value = shot.atmosphere.preset;
  els.insParticles.value = shot.atmosphere.particles ?? 'dust_motes';
  els.insShake.value = String(shot.camera.shake ?? 0);
  els.insBeams.checked = Boolean(shot.atmosphere.light_beams);
  els.insTransition.value = shot.transition ?? 'cut';

  const lead = shot.actors[shot.camera.target];
  els.insAnim.value = lead?.move?.anim ?? lead?.anim ?? 'idle_tense';
  els.insProp.value = lead?.prop ?? '';
  els.insFootsteps.value = lead?.auto_footsteps ?? '';
  els.insExpression.value = lead?.expression ?? 'neutral';
  els.insBokeh.value = String(shot.camera.bokeh ?? 0);
  els.insLoop.checked = Boolean(currentStory?.loop_seamless);
  els.insCaption.value = shot.caption?.text ?? '';
  els.insSubtext.value = shot.caption?.subtext ?? '';
}

function updateHud(): void {
  if (!currentStory) return;
  const total = Math.max(0.01, getTotalDuration(currentStory));
  const frame = Math.round(currentTime * currentStory.fps);
  els.timeReadout.textContent = `${currentTime.toFixed(2)}s / ${total.toFixed(2)}s · F${frame}`;
  els.scrubber.max = String(total);
  els.scrubber.value = String(currentTime);

  const mem = engine.getEstimatedTextureMemoryInfo();
  els.gpuMemInfo.textContent = `tex:${mem.textures} · geo:${mem.geometries} · dc:${mem.calls}`;

  const active = mapGlobalTimeToShot(currentStory, currentTime);
  if (active.shotIndex !== activeShotIdx) {
    activeShotIdx = active.shotIndex;
    populateInspector(active.shot);
  }
  document.querySelectorAll('.shot-card').forEach((el, idx) => {
    el.classList.toggle('active', idx === active.shotIndex);
  });
}

function renderSidebar(story: Story, doctor: DoctorReport): void {
  els.storyTitle.textContent = story.title;
  const pct = Math.min(100, (doctor.peak_vram_mb / Math.max(1, doctor.vram_budget_mb)) * 100);
  els.vramBarFill.style.width = `${pct.toFixed(1)}%`;
  els.vramBarFill.classList.toggle('warn', pct > 80);
  els.vramValue.textContent = `${doctor.peak_vram_mb.toFixed(0)} / ${doctor.vram_budget_mb} MB`;

  els.shotsList.innerHTML = '';
  let cursor = 0;
  story.shots.forEach((shot, i) => {
    const startAt = cursor;
    const summary = doctor.shots[i];
    const card = document.createElement('div');
    card.className = 'shot-card';
    card.innerHTML = `
      <div class="shot-card-title">${shot.id}</div>
      <div class="shot-card-meta">${shot.duration.toFixed(1)}s · ${shot.camera.preset} · ~${summary?.estimated_vram_mb ?? 0}MB</div>
    `;
    card.onclick = () => seekTo(startAt);
    els.shotsList.appendChild(card);
    cursor += shot.duration;
  });

  els.castList.innerHTML = '';
  for (const [id, c] of Object.entries(story.cast)) {
    const row = document.createElement('div');
    row.className = 'cast-row';
    row.innerHTML = `<strong>${id}</strong><span class="mono small">${c.height_meters.toFixed(2)}m</span>`;
    els.castList.appendChild(row);
  }

  const totalDur = Math.max(0.1, getTotalDuration(story));
  els.timelineTrack.innerHTML = '';
  cursor = 0;
  for (const shot of story.shots) {
    const startAt = cursor;
    const el = document.createElement('div');
    el.className = 'timeline-shot';
    el.style.width = `${(shot.duration / totalDur) * 100}%`;
    el.textContent = `${shot.id} (${shot.duration.toFixed(1)}s)`;
    for (const cue of shot.sfx) {
      const dot = document.createElement('div');
      dot.className = 'timeline-sfx-dot';
      dot.title = `${cue.file} @ +${cue.at}s`;
      dot.style.left = `${Math.min(96, Math.max(2, (cue.at / Math.max(0.1, shot.duration)) * 100))}%`;
      el.appendChild(dot);
    }
    el.onclick = () => seekTo(startAt);
    els.timelineTrack.appendChild(el);
    cursor += shot.duration;
  }

  els.doctorSummary.textContent = doctor.ok
    ? `OK — ${doctor.issues.length} warning(s)/note(s)`
    : `ERROR — ${doctor.issues.length} issue(s) need attention`;
  els.doctorSummary.style.color = doctor.ok ? '#86efac' : '#fca5a5';
  els.doctorIssues.innerHTML = '';
  if (doctor.issues.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'mono small';
    empty.style.color = '#86efac';
    empty.textContent = 'All 9:16 checks passed (frustum, safe-zone, VRAM, stride).';
    els.doctorIssues.appendChild(empty);
  } else {
    for (const iss of doctor.issues) {
      const item = document.createElement('div');
      item.className = `issue-item ${iss.severity}`;
      item.innerHTML = `<strong>${iss.code}</strong> (${iss.shot_id ?? 'global'}): ${iss.message}${
        iss.fix_hint ? `<div class="issue-hint">→ ${iss.fix_hint}</div>` : ''
      }`;
      els.doctorIssues.appendChild(item);
    }
  }
}

async function saveStory(story: Story): Promise<void> {
  const resp = await fetch(`${BRIDGE_BASE}/api/story`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(story),
  });
  if (resp.ok) {
    const data = (await resp.json()) as { doctor: DoctorReport };
    renderSidebar(story, data.doctor);
    await engine.renderAtTime(currentTime, els.chkSafeZones.checked);
    updateHud();
  }
}

async function getAudioBuffer(relFile: string): Promise<AudioBuffer | null> {
  if (!audioCtx) audioCtx = new AudioContext();
  if (audioCache.has(relFile)) return audioCache.get(relFile)!;
  try {
    const res = await fetch(`${BRIDGE_BASE}/project/${relFile.replace(/^\/+/, '')}`);
    if (!res.ok) return null;
    const arr = await res.arrayBuffer();
    const buf = await audioCtx.decodeAudioData(arr);
    audioCache.set(relFile, buf);
    return buf;
  } catch {
    return null;
  }
}

function stopBgm(): void {
  if (activeBgmNode) {
    try { activeBgmNode.stop(); } catch { /* ignore */ }
    activeBgmNode = null;
  }
}

function stopVoice(): void {
  if (activeVoiceNode) {
    try { activeVoiceNode.stop(); } catch { /* ignore */ }
    activeVoiceNode = null;
  }
}

/** Starts the narration at the current playhead position. */
async function startVoiceIfEnabled(): Promise<void> {
  stopVoice();
  const voice = currentStory?.voice;
  if (!els.chkAudio.checked || !voice) return;
  const buf = await getAudioBuffer(voice.file);
  if (!buf || !audioCtx || !playing) return;
  stopVoice();
  const offset = currentTime - (voice.at ?? 0);
  if (offset >= buf.duration) return;
  const src = audioCtx.createBufferSource();
  src.buffer = buf;
  const gain = audioCtx.createGain();
  gain.gain.value = voice.volume ?? 1;
  src.connect(gain).connect(audioCtx.destination);
  src.start(audioCtx.currentTime + Math.max(0, -offset), Math.max(0, offset));
  activeVoiceNode = src;
}

async function startBgmIfEnabled(): Promise<void> {
  stopBgm();
  if (!els.chkAudio.checked || !currentStory?.bgm) return;
  const buf = await getAudioBuffer(currentStory.bgm.file);
  if (!buf || !audioCtx || !playing) return;
  const src = audioCtx.createBufferSource();
  src.buffer = buf;
  src.loop = true;
  const gain = audioCtx.createGain();
  gain.gain.value = currentStory.bgm.volume;
  src.connect(gain).connect(audioCtx.destination);
  src.start();
  activeBgmNode = src;
}

async function playSfxCue(file: string, volume: number): Promise<void> {
  if (!els.chkAudio.checked) return;
  const buf = await getAudioBuffer(file);
  if (!buf || !audioCtx) return;
  const src = audioCtx.createBufferSource();
  src.buffer = buf;
  const gain = audioCtx.createGain();
  gain.gain.value = volume;
  src.connect(gain).connect(audioCtx.destination);
  src.start();
}

function seekTo(timeSec: number): void {
  if (!currentStory) return;
  currentTime = Math.max(0, Math.min(getTotalDuration(currentStory), timeSec));
  lastTriggeredSfx.clear();
  if (playing) void startVoiceIfEnabled();
  void engine.renderAtTime(currentTime, els.chkSafeZones.checked).then(updateHud);
}

function stopPlayback(): void {
  playing = false;
  if (playRaf !== null) {
    cancelAnimationFrame(playRaf);
    playRaf = null;
  }
  stopBgm();
  stopVoice();
  els.btnPlay.textContent = 'Play';
  els.idlePill.textContent = 'GPU: On-Demand';
}

function tickPlayback(now: number): void {
  if (!playing || !currentStory) return;
  const dt = Math.min(0.1, (now - lastPerf) / 1000);
  lastPerf = now;
  const prevTime = currentTime;
  currentTime += dt;
  const total = getTotalDuration(currentStory);
  if (currentTime >= total) {
    currentTime = 0;
    lastTriggeredSfx.clear();
    void startVoiceIfEnabled();
  }
  let cursor = 0;
  for (let i = 0; i < currentStory.shots.length; i++) {
    const shot = currentStory.shots[i];
    for (let j = 0; j < shot.sfx.length; j++) {
      const cue = shot.sfx[j];
      const cueTime = cursor + cue.at;
      const key = `${i}_${j}`;
      if (!lastTriggeredSfx.has(key) && cueTime >= prevTime && cueTime <= currentTime) {
        lastTriggeredSfx.add(key);
        void playSfxCue(cue.file, cue.volume);
      }
    }
    const autoSteps = computeAutoFootstepTimes(shot);
    for (let k = 0; k < autoSteps.length; k++) {
      const step = autoSteps[k];
      const stepTime = cursor + step.at;
      const key = `step_${i}_${k}`;
      if (!lastTriggeredSfx.has(key) && stepTime >= prevTime && stepTime <= currentTime) {
        lastTriggeredSfx.add(key);
        void playSfxCue(step.file, step.volume);
      }
    }
    cursor += shot.duration;
  }
  void engine.renderAtTime(currentTime, els.chkSafeZones.checked).then(updateHud);
  playRaf = requestAnimationFrame(tickPlayback);
}

async function fetchHealthAndStory(): Promise<void> {
  try {
    const hResp = await fetch(`${BRIDGE_BASE}/api/health`);
    if (hResp.ok) {
      const h = (await hResp.json()) as BridgeHealth;
      els.bridgePill.textContent = 'Bridge: Live';
      els.bridgePill.className = 'pill pill-ok';
      els.encoderPill.textContent = `Encoder: ${h.encoder.encoder}${h.encoder.hardware_accelerated ? ' (HW)' : ' (CPU)'}`;
    }
    const sResp = await fetch(`${BRIDGE_BASE}/api/story`);
    if (!sResp.ok) throw new Error(`HTTP ${sResp.status}`);
    const data = (await sResp.json()) as { story: Story; doctor: DoctorReport };
    currentStory = data.story;
    activeShotIdx = -1;
    // import_voice always writes the same file name
    if (data.story.voice) audioCache.delete(data.story.voice.file);
    renderSidebar(data.story, data.doctor);
    await engine.loadStory(data.story);
    await engine.renderAtTime(currentTime, els.chkSafeZones.checked);
    updateHud();
    setLog(`Loaded "${data.story.title}" — bidirectional editing & MCP ready.`);
  } catch (err) {
    els.bridgePill.textContent = 'Bridge: Offline';
    els.bridgePill.className = 'pill pill-err';
    setLog(`Start Rust bridge: fastermilender serve examples/the-locked-basement (${String(err)})`);
  }
}

function connectSse(): void {
  const es = new EventSource(`${BRIDGE_BASE}/api/events`);
  es.addEventListener('story-updated', () => {
    void fetchHealthAndStory();
  });
  es.addEventListener('mcp-render-request', (ev) => {
    void (async () => {
      if (!currentStory) return;
      const req = JSON.parse((ev as MessageEvent).data) as {
        action: string;
        request_id: string;
        output_file: string;
        safe_zones?: boolean;
        time_secs?: number;
        headline?: string;
      };
      if (req.action === 'storyboard') {
        const res = await exportStoryboardPng(engine, currentStory, {
          outputFile: req.output_file,
          requestId: req.request_id,
          safeZones: req.safe_zones ?? true,
          bridgeBase: BRIDGE_BASE,
        });
        const expSummary = res.exposure
          ? ` | Exposure: ${res.exposure.ok ? 'OK' : res.exposure.warnings.join('; ')}`
          : '';
        setLog(`MCP storyboard saved: ${res.output_path}${expSummary}`);
      } else if (req.action === 'thumbnail') {
        const outPath = await exportThumbnailPng(engine, currentStory, {
          outputFile: req.output_file,
          requestId: req.request_id,
          timeSecs: req.time_secs,
          headline: req.headline,
          bridgeBase: BRIDGE_BASE,
        });
        setLog(`MCP thumbnail saved: ${outPath}`);
      } else if (req.action === 'video') {
        await runVideoExport(req.output_file);
      }
    })();
  });
}

async function runVideoExport(outputFile = 'renders/final.mp4'): Promise<void> {
  if (!currentStory) return;
  stopPlayback();
  els.btnExportMp4.disabled = true;
  els.btnStoryboard.disabled = true;
  els.exportProgress.classList.remove('hidden');
  try {
    const outPath = await exportVideoMp4(
      engine,
      currentStory,
      (frame, total, status) => {
        els.exportBarFill.style.width = `${((frame / Math.max(1, total)) * 100).toFixed(1)}%`;
        els.exportStatus.textContent = status;
      },
      { outputFile, bridgeBase: BRIDGE_BASE }
    );
    setLog(`MP4 exported: ${outPath}`);
    els.exportStatus.textContent = 'Done!';
  } catch (err) {
    setLog(`Export error: ${String(err)}`);
    els.exportStatus.textContent = 'Failed';
  } finally {
    els.btnExportMp4.disabled = false;
    els.btnStoryboard.disabled = false;
    await engine.renderAtTime(currentTime, els.chkSafeZones.checked);
  }
}

// Controls
els.btnPlay.onclick = () => {
  if (playing) {
    stopPlayback();
  } else if (currentStory) {
    playing = true;
    els.btnPlay.textContent = 'Pause';
    els.idlePill.textContent = 'GPU: Active';
    lastPerf = performance.now();
    void startBgmIfEnabled();
    void startVoiceIfEnabled();
    playRaf = requestAnimationFrame(tickPlayback);
  }
};

els.scrubber.oninput = () => seekTo(parseFloat(els.scrubber.value));
els.chkSafeZones.onchange = () => engine.setShowSafeZones(els.chkSafeZones.checked);
els.postfxSelect.onchange = () => engine.setPostFxMode(els.postfxSelect.value as PostFxMode);

els.btnCamMode.onclick = () => {
  cameraMode = cameraMode === 'director' ? 'free_orbit' : 'director';
  els.btnCamMode.textContent =
    cameraMode === 'director' ? 'Mode: Director 9:16' : 'Mode: Free Orbit + Drag';
  engine.setCameraMode(cameraMode);
};

els.templateSelect.onchange = async () => {
  const tpl = els.templateSelect.value;
  if (!tpl) return;
  const resp = await fetch(`${BRIDGE_BASE}/api/story/template`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ template: tpl }),
  });
  els.templateSelect.value = '';
  if (resp.ok) {
    currentTime = 0;
    setLog(`Loaded template "${tpl}".`);
  }
};

els.btnSaveShot.onclick = () => {
  if (!currentStory || activeShotIdx < 0) return;
  const shot = currentStory.shots[activeShotIdx];
  currentStory.loop_seamless = els.insLoop.checked;
  shot.duration = Math.max(0.5, parseFloat(els.insDuration.value) || shot.duration);
  shot.camera.fov = Math.min(95, Math.max(15, parseFloat(els.insFov.value) || shot.camera.fov));
  shot.camera.preset = els.insCamera.value;
  shot.camera.shake = Math.min(1, Math.max(0, parseFloat(els.insShake.value) || 0));
  shot.camera.bokeh = Math.min(4, Math.max(0, parseFloat(els.insBokeh.value) || 0));
  shot.atmosphere.preset = els.insAtmo.value;
  shot.atmosphere.particles = els.insParticles.value;
  shot.atmosphere.light_beams = els.insBeams.checked;
  shot.transition = els.insTransition.value || 'cut';

  const lead = shot.actors[shot.camera.target];
  if (lead) {
    if (lead.move) lead.move.anim = els.insAnim.value;
    else lead.anim = els.insAnim.value;
    lead.prop = els.insProp.value || null;
    lead.auto_footsteps = els.insFootsteps.value || null;
    lead.expression = els.insExpression.value || 'neutral';
  }
  const text = els.insCaption.value.trim();
  if (text) {
    shot.caption = {
      text,
      subtext: els.insSubtext.value.trim() || null,
      style: shot.caption?.style ?? 'english_shorts_bold',
      safe_zone: true,
      from: shot.caption?.from ?? 0.1,
      to: shot.caption?.to ?? shot.duration - 0.1,
    };
  } else {
    shot.caption = null;
  }
  void saveStory(currentStory).then(() => setLog(`Saved shot "${shot.id}" to story.json.`));
};

els.btnAddShot.onclick = () => {
  if (!currentStory) return;
  const lead = Object.keys(currentStory.cast)[0] ?? 'marcus';
  const last = currentStory.shots[currentStory.shots.length - 1];
  const nextId = `shot_${currentStory.shots.length + 1}_custom`;
  currentStory.shots.push({
    id: nextId,
    duration: 2.5,
    environment: last?.environment ?? 'envs/dim_hallway.glb',
    transition: 'cut',
    atmosphere: { preset: 'cold_night', fog_density: 0.08, light_beams: true, particles: 'dust_motes' },
    camera: { preset: 'orbit_dramatic', target: lead, fov: 46, shake: 0.08 },
    actors: { [lead]: { pos: [0, 0, 0], anim: 'idle_tense', prop: 'flashlight' } },
    stage_actions: [],
    sfx: [],
    caption: { text: 'WAIT.', subtext: 'DID YOU HEAR THAT?', style: 'english_shorts_bold', safe_zone: true },
  });
  void saveStory(currentStory).then(() => setLog(`Added "${nextId}".`));
};

els.btnAutofix.onclick = async () => {
  const resp = await fetch(`${BRIDGE_BASE}/api/story/autofix`, { method: 'POST' });
  if (resp.ok) {
    const data = (await resp.json()) as { fixes: string[]; story: Story; doctor: DoctorReport };
    currentStory = data.story;
    renderSidebar(data.story, data.doctor);
    await engine.renderAtTime(currentTime, els.chkSafeZones.checked);
    updateHud();
    setLog(
      data.fixes.length > 0
        ? `Auto-Fixed (${data.fixes.length}): ${data.fixes.join(' | ')}`
        : 'Scene Doctor found nothing to fix.'
    );
  }
};

els.fileImportGlb.onchange = async () => {
  const file = els.fileImportGlb.files?.[0];
  if (!file) return;
  const category = els.importCategory.value;
  setLog(`Optimizing & importing ${file.name} (max 1024px textures)...`);
  const resp = await fetch(
    `${BRIDGE_BASE}/api/assets/import-glb?category=${encodeURIComponent(category)}&filename=${encodeURIComponent(file.name)}&max_dim=1024`,
    { method: 'POST', body: file }
  );
  els.fileImportGlb.value = '';
  if (resp.ok) {
    const res = (await resp.json()) as { path: string; inspect: { estimated_vram_mb: number } };
    setLog(`Imported ${res.path} (~${res.inspect.estimated_vram_mb.toFixed(1)} MB VRAM).`);
  } else {
    setLog(`Import failed: HTTP ${resp.status}`);
  }
};

els.btnStoryboard.onclick = async () => {
  if (!currentStory) return;
  els.btnStoryboard.disabled = true;
  try {
    const res = await exportStoryboardPng(engine, currentStory, {
      safeZones: els.chkSafeZones.checked,
      bridgeBase: BRIDGE_BASE,
    });
    const expSummary = res.exposure
      ? ` | Exposure: ${res.exposure.ok ? 'OK' : res.exposure.warnings.join('; ')}`
      : '';
    setLog(`Storyboard saved: ${res.output_path}${expSummary}`);
  } finally {
    els.btnStoryboard.disabled = false;
  }
};

els.btnThumbnail.onclick = async () => {
  if (!currentStory) return;
  els.btnThumbnail.disabled = true;
  try {
    const outPath = await exportThumbnailPng(engine, currentStory, {
      bridgeBase: BRIDGE_BASE,
    });
    setLog(`Thumbnail saved: ${outPath}`);
  } catch (err) {
    setLog(`Thumbnail error: ${String(err)}`);
  } finally {
    els.btnThumbnail.disabled = false;
  }
};

els.btnExportMp4.onclick = () => void runVideoExport('renders/final.mp4');

void fetchHealthAndStory();
connectSse();
