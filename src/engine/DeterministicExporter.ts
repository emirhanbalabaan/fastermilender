import type { ExposureReport, Story } from '../types';
import { SceneEngine } from './SceneEngine';
import { getTotalFrames } from './timeline';

function canvasToBlob(canvas: HTMLCanvasElement, mime: string, quality?: number): Promise<Blob> {
  return new Promise((resolve, reject) => {
    canvas.toBlob(
      (blob) => {
        if (blob) resolve(blob);
        else reject(new Error(`Failed to encode canvas as ${mime}`));
      },
      mime,
      quality
    );
  });
}

/**
 * Synchronous JPEG encoding for the frame loop. `toBlob` waits for browser idle time,
 * which can add more than a second per frame while the GPU is busy.
 */
function canvasToJpeg(canvas: HTMLCanvasElement, quality: number): Uint8Array {
  const binary = atob(canvas.toDataURL('image/jpeg', quality).split(',', 2)[1]);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

export interface StoryboardUploadResult {
  output_path: string;
  exposure?: ExposureReport | null;
}

/**
 * Renders a `Rows = Shots × 3 Columns (START 8%, MID 50%, END 92%)` 9:16 contact sheet PNG
 * directly from the Three.js GPU viewport and uploads it to the Rust bridge for Exposure analysis.
 */
export async function exportStoryboardPng(
  engine: SceneEngine,
  story: Story,
  options: { outputFile?: string; requestId?: string; safeZones?: boolean; bridgeBase?: string } = {}
): Promise<StoryboardUploadResult> {
  const safeZones = options.safeZones ?? true;
  const outputFile = options.outputFile ?? 'previews/storyboard.png';
  const bridgeBase = options.bridgeBase ?? '';

  const prevW = engine.compositeCanvas.width;
  const prevH = engine.compositeCanvas.height;
  const tileW = 300;
  const tileH = 533;
  const pad = 12;
  const rows = Math.max(1, story.shots.length);
  const cols = 3;
  const moments: Array<[string, number]> = [
    ['START', 0.08],
    ['MID', 0.5],
    ['END', 0.92],
  ];

  const sheet = document.createElement('canvas');
  sheet.width = cols * tileW + (cols + 1) * pad;
  sheet.height = rows * tileH + (rows + 1) * pad;
  const sctx = sheet.getContext('2d')!;
  sctx.fillStyle = '#0a0c12';
  sctx.fillRect(0, 0, sheet.width, sheet.height);

  engine.setRenderSize(tileW, tileH);

  let cursor = 0;
  for (let r = 0; r < story.shots.length; r++) {
    const shot = story.shots[r];
    const oy = pad + r * (tileH + pad);
    for (let c = 0; c < moments.length; c++) {
      const [label, u] = moments[c];
      await engine.renderAtTime(cursor + shot.duration * u, safeZones, true);
      const ox = pad + c * (tileW + pad);
      sctx.drawImage(engine.compositeCanvas, ox, oy, tileW, tileH);

      sctx.fillStyle = 'rgba(0,0,0,0.74)';
      sctx.fillRect(ox + 6, oy + 6, tileW - 12, 24);
      sctx.fillStyle = '#facc15';
      sctx.font = '700 11px monospace';
      sctx.fillText(
        `${shot.id} [${label}] ${shot.camera.preset}`,
        ox + 12,
        oy + 22,
        tileW - 24
      );
    }
    cursor += shot.duration;
  }

  engine.setRenderSize(prevW, prevH);
  await engine.renderAtTime(0, safeZones);

  const pngBlob = await canvasToBlob(sheet, 'image/png');
  const qs = new URLSearchParams({ output_file: outputFile });
  if (options.requestId) qs.set('request_id', options.requestId);

  const resp = await fetch(`${bridgeBase}/api/storyboard/upload?${qs.toString()}`, {
    method: 'POST',
    headers: { 'Content-Type': 'image/png' },
    body: pngBlob,
  });
  if (!resp.ok) {
    throw new Error(`Storyboard upload failed: HTTP ${resp.status}`);
  }
  return (await resp.json()) as StoryboardUploadResult;
}

/**
 * Deterministic fixed-timestep (`t = frame / fps`) 1080x1920 MP4 exporter.
 */
export async function exportVideoMp4(
  engine: SceneEngine,
  story: Story,
  onProgress: (frame: number, totalFrames: number, status: string) => void,
  options: { outputFile?: string; bridgeBase?: string } = {}
): Promise<string> {
  const bridgeBase = options.bridgeBase ?? '';
  const outputFile = options.outputFile ?? 'renders/final.mp4';
  const [targetW, targetH] = story.resolution;
  const totalFrames = getTotalFrames(story);
  const prevW = engine.compositeCanvas.width;
  const prevH = engine.compositeCanvas.height;

  onProgress(0, totalFrames, 'Starting FFmpeg pipe...');
  const startResp = await fetch(`${bridgeBase}/api/export/start`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ output_file: outputFile, format: 'mjpeg' }),
  });
  if (!startResp.ok) {
    const errText = await startResp.text();
    throw new Error(`Export start failed: ${errText}`);
  }

  engine.setRenderSize(targetW, targetH);
  try {
    for (let frame = 0; frame < totalFrames; frame++) {
      const globalTime = frame / Math.max(1, story.fps);
      await engine.renderVideoFrame(globalTime);
      const jpg = canvasToJpeg(engine.compositeCanvas, 0.94);
      const frameResp = await fetch(`${bridgeBase}/api/export/frame`, {
        method: 'POST',
        headers: { 'Content-Type': 'image/jpeg' },
        body: jpg,
      });
      if (!frameResp.ok) {
        throw new Error(`Frame ${frame} upload failed: HTTP ${frameResp.status}`);
      }
      if (frame % 5 === 0 || frame === totalFrames - 1) {
        onProgress(frame + 1, totalFrames, `Encoding frame ${frame + 1}/${totalFrames}`);
      }
    }
  } finally {
    engine.setRenderSize(prevW, prevH);
  }

  onProgress(totalFrames, totalFrames, 'Muxing H.264 + 3D spatial SFX audio...');
  const finishResp = await fetch(`${bridgeBase}/api/export/finish`, { method: 'POST' });
  if (!finishResp.ok) {
    const errText = await finishResp.text();
    throw new Error(`Export finish failed: ${errText}`);
  }
  const finished = (await finishResp.json()) as { output_path: string };
  return finished.output_path;
}

/**
 * Renders a high-contrast 1080x1920 YouTube Shorts thumbnail PNG from the peak-tension shot
 * (or explicit `timeSecs`) and uploads it to the Rust bridge.
 */
export async function exportThumbnailPng(
  engine: SceneEngine,
  story: Story,
  options: { outputFile?: string; requestId?: string; timeSecs?: number; headline?: string; bridgeBase?: string } = {}
): Promise<string> {
  const bridgeBase = options.bridgeBase ?? '';
  const outputFile = options.outputFile ?? 'previews/thumbnail.png';
  const prevW = engine.compositeCanvas.width;
  const prevH = engine.compositeCanvas.height;

  // Find peak-tension moment if no explicit timestamp is given
  let targetTime = options.timeSecs ?? 0;
  let pickedShot = story.shots[0];
  if (options.timeSecs === undefined) {
    let bestScore = -1e9;
    let cursor = 0;
    for (const s of story.shots) {
      const maxSfx = s.sfx.reduce((m, c) => Math.max(m, c.volume), 0);
      const redBonus = s.atmosphere.preset === 'emergency_red' ? 2.0 : 0.0;
      const score = (s.camera.shake ?? 0) * 3.0 + redBonus + maxSfx + (s.stage_actions?.length ?? 0) * 0.5;
      if (score > bestScore) {
        bestScore = score;
        targetTime = cursor + s.duration * 0.58;
        pickedShot = s;
      }
      cursor += s.duration;
    }
  }

  engine.setRenderSize(1080, 1920);
  await engine.renderAtTime(targetTime, false, true);

  const thumb = document.createElement('canvas');
  thumb.width = 1080;
  thumb.height = 1920;
  const ctx = thumb.getContext('2d')!;
  ctx.drawImage(engine.compositeCanvas, 0, 0, 1080, 1920);

  // Bold high-CTR crimson poster frame + headline badge
  ctx.strokeStyle = '#ef4444';
  ctx.lineWidth = 18;
  ctx.strokeRect(9, 9, 1062, 1902);
  const headline = options.headline ?? pickedShot?.caption?.text ?? story.title.toUpperCase();
  ctx.fillStyle = 'rgba(8, 10, 16, 0.78)';
  ctx.fillRect(68, 220, 944, 152);
  ctx.fillStyle = '#facc15';
  ctx.fillRect(68, 220, 18, 152);
  ctx.font = '900 76px "Inter", "Segoe UI", system-ui, sans-serif';
  ctx.textAlign = 'left';
  ctx.textBaseline = 'middle';
  ctx.fillText(headline, 112, 298, 868);

  engine.setRenderSize(prevW, prevH);
  await engine.renderAtTime(targetTime, true);

  const pngBlob = await canvasToBlob(thumb, 'image/png');
  const qs = new URLSearchParams({ output_file: outputFile });
  if (options.requestId) qs.set('request_id', options.requestId);
  const resp = await fetch(`${bridgeBase}/api/thumbnail/upload?${qs.toString()}`, {
    method: 'POST',
    headers: { 'Content-Type': 'image/png' },
    body: pngBlob,
  });
  if (!resp.ok) {
    throw new Error(`Thumbnail upload failed: HTTP ${resp.status}`);
  }
  const uploaded = (await resp.json()) as { output_path: string };
  return uploaded.output_path;
}
