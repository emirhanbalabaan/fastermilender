import * as THREE from 'three';
import type { Shot, Story } from '../types';
import { applyCameraRig } from './CameraRig';
import { RealisticLook } from './RealisticLook';
import { sampleActorPosition } from './timeline';

/**
 * Sub-frame motion blur for video export, with the thresholds of the balaban-shorts renderer:
 * a frame is averaged in linear light only when something crosses the picture fast enough.
 */
const MAX_SAMPLES = 12;
const MIN_PX = 15;
const SAMPLE_GAP_PX = 5;
/** Above this distance between samples a moving object splits into ghost copies, so the shutter closes earlier. */
const MAX_GAP_PX = 8;

export interface BlurPlan {
  samples: number;
  shutter: number;
}

export type BlurMode = 'auto' | 'all' | 'off';

export function blurModeForShot(story: Story, shot: Shot): BlurMode {
  const spec = story.motion_blur;
  if (spec?.full_shots?.includes(shot.id)) return 'all';
  if (spec?.mode === 'auto' || spec?.mode === 'all' || spec?.mode === 'off') return spec.mode;
  return RealisticLook.handles(shot.atmosphere.preset) ? 'auto' : 'off';
}

export function planBlur(px: number, mode: BlurMode, shutter = 0.5): BlurPlan {
  if (mode === 'off') return { samples: 1, shutter: 0 };
  if (mode === 'auto' && px < MIN_PX) return { samples: 1, shutter: 0 };
  const samples =
    mode === 'all'
      ? MAX_SAMPLES
      : Math.max(3, Math.min(MAX_SAMPLES, Math.floor((px * shutter) / SAMPLE_GAP_PX) + 2));
  const open = px > 0 ? Math.min(shutter, (MAX_GAP_PX * (samples - 1)) / px) : shutter;
  return { samples, shutter: open };
}

const camA = new THREE.PerspectiveCamera();
const camB = new THREE.PerspectiveCamera();

/** Largest on-screen movement in pixels per frame of the camera view and of each actor. */
export function screenMotionPx(
  shot: Shot,
  shotIndex: number,
  castHeights: Record<string, number>,
  localTime: number,
  fps: number,
  width: number,
  height: number
): number {
  const dur = Math.max(0.001, shot.duration);
  const t0 = Math.max(0, localTime - 0.5 / fps);
  const t1 = Math.min(dur, localTime + 0.5 / fps);
  if (t1 - t0 < 1e-5) return 0;
  const perFrame = 1 / fps / (t1 - t0);
  for (const [cam, t] of [[camA, t0], [camB, t1]] as const) {
    cam.aspect = width / height;
    applyCameraRig(cam, shot.camera, shot, castHeights, shotIndex, t, t / dur);
  }

  let max = 0;
  const a = new THREE.Vector3();
  const b = new THREE.Vector3();
  const measure = (p0: THREE.Vector3, p1: THREE.Vector3): void => {
    a.copy(p0).project(camA);
    b.copy(p1).project(camB);
    if (a.z > 1 || b.z > 1 || Math.max(Math.abs(a.x), Math.abs(a.y)) > 1.15) return;
    max = Math.max(max, Math.hypot(((a.x - b.x) * width) / 2, ((a.y - b.y) * height) / 2) * perFrame);
  };

  let depth = Infinity;
  for (const [id, action] of Object.entries(shot.actors)) {
    const h = (castHeights[id] ?? 1.75) * 0.6;
    const p0 = new THREE.Vector3(...sampleActorPosition(action, t0 / dur));
    const p1 = new THREE.Vector3(...sampleActorPosition(action, t1 / dur));
    p0.y += h;
    p1.y += h;
    measure(p0, p1);
    const d = p0.distanceTo(camA.position);
    const inView = a.copy(p0).project(camA).z < 1 && Math.abs(a.x) < 1.2 && Math.abs(a.y) < 1.2;
    if (inView) depth = Math.min(depth, d);
  }
  const key = shot.camera.keyframes?.[0];
  if (key) depth = Math.min(depth, new THREE.Vector3(...key.look).distanceTo(new THREE.Vector3(...key.pos)));
  if (!Number.isFinite(depth)) depth = 6;
  depth = Math.max(1.2, depth);

  for (const x of [-0.8, 0, 0.8]) {
    for (const y of [-0.8, 0, 0.8]) {
      const dir = new THREE.Vector3(x, y, 0.5).unproject(camA).sub(camA.position).normalize();
      const p = dir.multiplyScalar(depth).add(camA.position);
      measure(p, p);
    }
  }
  return max;
}

const TO_LINEAR = new Float32Array(256).map((_, i) => Math.pow(i / 255, 2.2));
const FROM_LINEAR = new Uint8ClampedArray(4096).map((_, i) => Math.round(Math.pow(i / 4095, 1 / 2.2) * 255));

/** Averages rendered sub-frames in linear light. */
export class FrameAccumulator {
  private canvas = document.createElement('canvas');
  private ctx = this.canvas.getContext('2d', { willReadFrequently: true })!;
  private sum = new Float32Array(0);
  private count = 0;

  begin(width: number, height: number): void {
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }
    const n = width * height * 3;
    if (this.sum.length !== n) this.sum = new Float32Array(n);
    else this.sum.fill(0);
    this.count = 0;
  }

  add(source: HTMLCanvasElement): void {
    const { width, height } = this.canvas;
    this.ctx.drawImage(source, 0, 0, width, height);
    const px = this.ctx.getImageData(0, 0, width, height).data;
    for (let i = 0, k = 0; i < px.length; i += 4, k += 3) {
      this.sum[k] += TO_LINEAR[px[i]];
      this.sum[k + 1] += TO_LINEAR[px[i + 1]];
      this.sum[k + 2] += TO_LINEAR[px[i + 2]];
    }
    this.count++;
  }

  drawTo(target: CanvasRenderingContext2D): void {
    const { width, height } = this.canvas;
    const out = target.createImageData(width, height);
    const scale = 4095 / Math.max(1, this.count);
    for (let i = 0, k = 0; i < out.data.length; i += 4, k += 3) {
      out.data[i] = FROM_LINEAR[(this.sum[k] * scale + 0.5) | 0];
      out.data[i + 1] = FROM_LINEAR[(this.sum[k + 1] * scale + 0.5) | 0];
      out.data[i + 2] = FROM_LINEAR[(this.sum[k + 2] * scale + 0.5) | 0];
      out.data[i + 3] = 255;
    }
    target.putImageData(out, 0, 0);
  }
}
