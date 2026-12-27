import type { ActorAction, LookTarget, MoveSpec, Shot, StageAction, Story, WeatherEvent } from '../types';

export interface ShotTimeMapping {
  shotIndex: number;
  shot: Shot;
  shotStart: number;
  localTime: number;
  u: number; // normalized [0..1]
}

export function getTotalDuration(story: Story): number {
  return story.shots.reduce((sum, s) => sum + Math.max(0, s.duration), 0);
}

export function getTotalFrames(story: Story): number {
  return Math.max(1, Math.round(getTotalDuration(story) * Math.max(1, story.fps)));
}

export function mapGlobalTimeToShot(story: Story, globalTime: number): ShotTimeMapping {
  if (story.shots.length === 0) {
    throw new Error('Story contains no shots.');
  }
  const t = Math.max(0, globalTime);
  let cursor = 0;
  for (let i = 0; i < story.shots.length; i++) {
    const shot = story.shots[i];
    const dur = Math.max(0.001, shot.duration);
    if (t < cursor + dur || i === story.shots.length - 1) {
      const localTime = Math.min(dur, Math.max(0, t - cursor));
      return {
        shotIndex: i,
        shot,
        shotStart: cursor,
        localTime,
        u: Math.min(1, Math.max(0, localTime / dur)),
      };
    }
    cursor += dur;
  }
  const last = story.shots[story.shots.length - 1];
  return {
    shotIndex: story.shots.length - 1,
    shot: last,
    shotStart: Math.max(0, cursor - last.duration),
    localTime: last.duration,
    u: 1,
  };
}

function catmullRom3(
  p0: [number, number, number],
  p1: [number, number, number],
  p2: [number, number, number],
  p3: [number, number, number],
  t: number
): [number, number, number] {
  const t2 = t * t;
  const t3 = t2 * t;
  const calc = (i: 0 | 1 | 2) =>
    0.5 *
    (2 * p1[i] +
      (-p0[i] + p2[i]) * t +
      (2 * p0[i] - 5 * p1[i] + 4 * p2[i] - p3[i]) * t2 +
      (-p0[i] + 3 * p1[i] - 3 * p2[i] + p3[i]) * t3);
  return [calc(0), calc(1), calc(2)];
}

function buildSplineSamples(mv: MoveSpec): {
  pts: Array<[number, number, number]>;
  cumLen: number[];
  totalLen: number;
} {
  const wps = mv.waypoints ?? [];
  const ctrl: Array<[number, number, number]> = [mv.from, ...wps, mv.to];
  const segs = ctrl.length - 1;
  const totalSteps = Math.max(1, segs * 16);
  const pts: Array<[number, number, number]> = [];
  const cumLen: number[] = [];
  let acc = 0;

  for (let i = 0; i <= totalSteps; i++) {
    const g = (i / totalSteps) * segs;
    const seg = Math.min(segs - 1, Math.floor(g));
    const t = Math.min(1, Math.max(0, g - seg));
    const p1 = ctrl[seg];
    const p2 = ctrl[seg + 1];
    const p0: [number, number, number] =
      seg === 0 ? [p1[0] + (p1[0] - p2[0]), p1[1] + (p1[1] - p2[1]), p1[2] + (p1[2] - p2[2])] : ctrl[seg - 1];
    const p3: [number, number, number] =
      seg + 2 >= ctrl.length ? [p2[0] + (p2[0] - p1[0]), p2[1] + (p2[1] - p1[1]), p2[2] + (p2[2] - p1[2])] : ctrl[seg + 2];
    const p = catmullRom3(p0, p1, p2, p3, t);
    if (pts.length > 0) {
      const prev = pts[pts.length - 1];
      acc += Math.hypot(p[0] - prev[0], p[2] - prev[2]);
    }
    pts.push(p);
    cumLen.push(acc);
  }
  return { pts, cumLen, totalLen: acc };
}

export function getActorPathLength(action: ActorAction): number {
  const mv = action.move;
  if (!mv) return 0;
  if (!mv.waypoints || mv.waypoints.length === 0) {
    return Math.hypot(mv.to[0] - mv.from[0], mv.to[2] - mv.from[2]);
  }
  return buildSplineSamples(mv).totalLen;
}

export function sampleActorPosition(
  action: ActorAction,
  u: number
): [number, number, number] {
  const k = Math.min(1, Math.max(0, u));
  if (action.move) {
    if (!action.move.waypoints || action.move.waypoints.length === 0) {
      const [ax, ay, az] = action.move.from;
      const [bx, by, bz] = action.move.to;
      return [ax + (bx - ax) * k, ay + (by - ay) * k, az + (bz - az) * k];
    }
    const { pts, cumLen, totalLen } = buildSplineSamples(action.move);
    if (totalLen < 1e-4) return pts[0];
    const targetD = k * totalLen;
    for (let i = 1; i < cumLen.length; i++) {
      if (cumLen[i] >= targetD) {
        const segLen = Math.max(1e-5, cumLen[i] - cumLen[i - 1]);
        const frac = Math.min(1, Math.max(0, (targetD - cumLen[i - 1]) / segLen));
        const a = pts[i - 1];
        const b = pts[i];
        return [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac, a[2] + (b[2] - a[2]) * frac];
      }
    }
    return pts[pts.length - 1];
  }
  if (action.pos) {
    return [action.pos[0], action.pos[1], action.pos[2]];
  }
  return [0, 0, 0];
}

export function sampleActorTangent(
  action: ActorAction,
  u: number
): [number, number, number] | null {
  const mv = action.move;
  if (!mv) return null;
  if (!mv.waypoints || mv.waypoints.length === 0) {
    const dx = mv.to[0] - mv.from[0];
    const dz = mv.to[2] - mv.from[2];
    const len = Math.hypot(dx, dz);
    return len > 0.01 ? [dx / len, 0, dz / len] : null;
  }
  const p0 = sampleActorPosition(action, Math.max(0, u - 0.015));
  const p1 = sampleActorPosition(action, Math.min(1, u + 0.015));
  const dx = p1[0] - p0[0];
  const dz = p1[2] - p0[2];
  const len = Math.hypot(dx, dz);
  return len > 1e-4 ? [dx / len, 0, dz / len] : null;
}

/**
 * Computes distance-locked stride cycle phase (in radians) so legs never slide on straight or curved paths.
 */
export function computeStridePhase(
  action: ActorAction,
  u: number,
  strideLengthMeters = 1.25
): { distanceTraveled: number; phaseRad: number } {
  if (!action.move) {
    return { distanceTraveled: 0, phaseRad: 0 };
  }
  const k = Math.min(1, Math.max(0, u));
  const totalDist = getActorPathLength(action);
  const distanceTraveled = totalDist * k;
  const safeStride = Math.max(0.4, strideLengthMeters);
  return {
    distanceTraveled,
    phaseRad: (distanceTraveled / safeStride) * Math.PI * 2,
  };
}

export function evaluateEasing(u: number, mode: string, localTime = 0): number {
  const t = Math.min(1, Math.max(0, u));
  switch (mode) {
    case 'linear':
      return t;
    case 'ease_out_back': {
      const c1 = 1.70158;
      const c3 = c1 + 1;
      return 1 + c3 * Math.pow(t - 1, 3) + c1 * Math.pow(t - 1, 2);
    }
    case 'flicker': {
      const n =
        0.5 +
        0.3 * Math.sin(localTime * 19.3) +
        0.2 * Math.sin(localTime * 47.7 + 1.1) +
        0.15 * Math.cos(localTime * 9.7);
      return Math.min(1, Math.max(0, n));
    }
    default:
      // ease_in_out smoothstep
      return t * t * (3 - 2 * t);
  }
}

export interface EvaluatedStageAction {
  active: boolean;
  rotRad: [number, number, number] | null;
  transOffset: [number, number, number] | null;
  emissiveMult: number | null;
}

export function evaluateStageAction(
  sa: StageAction,
  localTime: number,
  shotDuration: number
): EvaluatedStageAction {
  const start = sa.from ?? 0;
  const end = sa.to ?? shotDuration;
  const span = Math.max(0.001, end - start);
  const rawU = (localTime - start) / span;
  if (rawU < 0) {
    return { active: false, rotRad: null, transOffset: null, emissiveMult: null };
  }
  const k = evaluateEasing(rawU, sa.easing || 'ease_in_out', localTime);
  const deg2rad = Math.PI / 180;
  const rotRad: [number, number, number] | null = sa.rotate_deg
    ? [
        (sa.rotate_deg[0][0] + (sa.rotate_deg[1][0] - sa.rotate_deg[0][0]) * k) * deg2rad,
        (sa.rotate_deg[0][1] + (sa.rotate_deg[1][1] - sa.rotate_deg[0][1]) * k) * deg2rad,
        (sa.rotate_deg[0][2] + (sa.rotate_deg[1][2] - sa.rotate_deg[0][2]) * k) * deg2rad,
      ]
    : null;
  const transOffset: [number, number, number] | null = sa.translate
    ? [
        sa.translate[0][0] + (sa.translate[1][0] - sa.translate[0][0]) * k,
        sa.translate[0][1] + (sa.translate[1][1] - sa.translate[0][1]) * k,
        sa.translate[0][2] + (sa.translate[1][2] - sa.translate[0][2]) * k,
      ]
    : null;
  const emissiveMult: number | null = sa.emissive_pulse
    ? sa.emissive_pulse[0] + (sa.emissive_pulse[1] - sa.emissive_pulse[0]) * k
    : null;
  return { active: true, rotRad, transOffset, emissiveMult };
}

export interface WeatherState {
  powerCutFactor: number; // 1.0 = normal lights, 0.08 = blackout
  lightningFlash: number; // 0..1+ surge intensity
  emergencyPulse: number; // 0..1 red strobe pulse
}

export function evaluateWeatherState(
  events: WeatherEvent[] | undefined,
  localTime: number
): WeatherState {
  let powerCutFactor = 1.0;
  let lightningFlash = 0.0;
  let emergencyPulse = 0.0;

  if (!events || events.length === 0) {
    return { powerCutFactor, lightningFlash, emergencyPulse };
  }

  for (const ev of events) {
    const dur = ev.duration ?? 0.45;
    const intensity = Math.max(0, ev.intensity ?? 1.0);
    const age = localTime - ev.at;
    if (age < 0) continue;

    if (ev.kind === 'lightning_flash') {
      if (age <= dur) {
        const u = age / Math.max(0.05, dur);
        // Realistic double-strike lightning envelope
        const strike1 = Math.exp(-Math.pow((u - 0.14) / 0.08, 2));
        const strike2 = 0.72 * Math.exp(-Math.pow((u - 0.56) / 0.11, 2));
        lightningFlash = Math.max(lightningFlash, Math.min(1.5, (strike1 + strike2) * intensity));
      }
    } else if (ev.kind === 'power_cut') {
      if (dur <= 0 || age <= dur) {
        const drop = Math.min(1, age / 0.08);
        const factor = 1.0 - drop * 0.92 * Math.min(1, intensity);
        powerCutFactor = Math.min(powerCutFactor, factor);
      }
    } else if (ev.kind === 'emergency_strobe') {
      if (dur <= 0 || age <= dur) {
        const strobe = Math.pow(0.5 + 0.5 * Math.sin(age * 9.2), 3.0) * intensity;
        emergencyPulse = Math.max(emergencyPulse, strobe);
      }
    }
  }
  return { powerCutFactor, lightningFlash, emergencyPulse };
}

export interface ArmIKResult {
  armRotX: number;
  armRotY: number;
  armRotZ: number;
  forearmRotX: number;
}

/**
 * Pure analytical 2-bone arm IK solver using law of cosines.
 * Expects `targetFromShoulder` in character local space (+Z forward, +Y up, -Y resting arm down).
 */
export function solveTwoBoneArmIK(
  targetFromShoulder: [number, number, number],
  upperLen = 0.27,
  lowerLen = 0.28
): ArmIKResult {
  const [tx, ty, tz] = targetFromShoulder;
  const maxReach = (upperLen + lowerLen) * 0.99;
  const minReach = Math.max(0.05, Math.abs(upperLen - lowerLen) + 0.02);
  const rawDist = Math.hypot(tx, ty, tz);
  const dist = Math.min(maxReach, Math.max(minReach, rawDist));

  // Direction pitch/yaw relative to straight-down (-Y) arm
  const horiz = Math.hypot(tx, tz);
  const forwardPitch = Math.atan2(tz, -ty); // >0 rotates forward toward +Z (Three.js rotation.x = -forwardPitch)
  const sideTilt = Math.atan2(tx, Math.max(0.05, Math.hypot(ty, tz)));

  const cosShoulder =
    (upperLen * upperLen + dist * dist - lowerLen * lowerLen) /
    (2 * upperLen * dist);
  const shoulderOffset = Math.acos(Math.max(-1, Math.min(1, cosShoulder)));

  const cosElbow =
    (upperLen * upperLen + lowerLen * lowerLen - dist * dist) /
    (2 * upperLen * lowerLen);
  const elbowInner = Math.acos(Math.max(-1, Math.min(1, cosElbow)));
  const elbowBend = -(Math.PI - elbowInner);

  const armRotX = -(forwardPitch - shoulderOffset * 0.65);
  const armRotY = horiz > 0.05 ? Math.atan2(tx, Math.max(0.05, Math.abs(tz))) * 0.25 : 0;
  const armRotZ = sideTilt * 0.65;
  return {
    armRotX: Math.max(-2.6, Math.min(1.2, armRotX)),
    armRotY: Math.max(-0.8, Math.min(0.8, armRotY)),
    armRotZ: Math.max(-1.2, Math.min(1.2, armRotZ)),
    forearmRotX: Math.max(-2.2, Math.min(0.0, elbowBend)),
  };
}

export interface BeatBlendState {
  prevAnim: string;
  nextAnim: string;
  prevExpression: string;
  nextExpression: string;
  blendWeight: number; // 0 = 100% prev, 1 = 100% next
  lookAt: LookTarget | null | undefined;
  reachTarget: LookTarget | null | undefined;
  reachWeight: number;
}

/**
 * Deterministic sub-shot beat crossfade resolver (smooth transition over `fadeDuration`).
 */
export function computeBeatBlend(
  action: ActorAction,
  localTime: number,
  fadeDuration = 0.28
): BeatBlendState {
  const baseAnim = (action.move?.anim ?? action.anim ?? 'idle_tense').toLowerCase();
  const baseExpr = (action.expression ?? 'neutral').toLowerCase();
  let prevAnim = baseAnim;
  let nextAnim = baseAnim;
  let prevExpression = baseExpr;
  let nextExpression = baseExpr;
  let blendWeight = 1.0;
  let lookAt = action.look_at;
  let reachTarget = action.reach_target;
  let reachWeight = reachTarget ? 1.0 : 0.0;

  const beats = action.beats ?? [];
  if (beats.length > 0) {
    const sorted = [...beats].sort((a, b) => a.at - b.at);
    for (const beat of sorted) {
      if (localTime >= beat.at) {
        prevAnim = nextAnim;
        nextAnim = beat.anim.toLowerCase();
        if (beat.expression) {
          prevExpression = nextExpression;
          nextExpression = beat.expression.toLowerCase();
        }
        const age = localTime - beat.at;
        blendWeight = Math.min(1, Math.max(0, age / Math.max(0.01, fadeDuration)));
        if (beat.look_at !== undefined && beat.look_at !== null) {
          lookAt = beat.look_at;
        }
        if (beat.reach_target !== undefined) {
          reachTarget = beat.reach_target;
          reachWeight = reachTarget ? blendWeight : 0.0;
        }
      }
    }
  }
  return {
    prevAnim,
    nextAnim,
    prevExpression,
    nextExpression,
    blendWeight,
    lookAt,
    reachTarget,
    reachWeight,
  };
}

export interface AutoFootstepEvent {
  at: number;
  file: string;
  volume: number;
}

/** Mirrors Rust `audio_sfx::generate_auto_footstep_cues` along straight or curved Catmull-Rom paths. */
export function computeAutoFootstepTimes(shot: Shot): AutoFootstepEvent[] {
  const events: AutoFootstepEvent[] = [];
  for (const action of Object.values(shot.actors)) {
    const surface = action.auto_footsteps;
    const mv = action.move;
    if (!surface || !mv) continue;
    const file =
      surface === 'wet'
        ? 'sfx/step_wet_single.wav'
        : surface === 'metal'
          ? 'sfx/step_metal_single.wav'
          : surface === 'wood'
            ? 'sfx/step_wood_single.wav'
            : null;
    if (!file) continue;
    const dist = getActorPathLength(action);
    if (dist < 0.15 || shot.duration <= 0.1) continue;
    const animLower = mv.anim.toLowerCase();
    const stride = animLower.startsWith('run')
      ? 1.85
      : animLower === 'walk_cautious'
        ? 1.15
        : 1.35;
    const halfStride = stride * 0.5;
    let k = 0;
    while ((k + 0.35) * halfStride < dist) {
      const u = ((k + 0.35) * halfStride) / dist;
      events.push({
        at: u * shot.duration,
        file,
        volume: k % 2 === 0 ? 0.76 : 0.68,
      });
      k += 1;
    }
  }
  return events;
}

export interface SafeZoneBox {
  left: number;
  right: number;
  top: number;
  bottom: number;
  width: number;
  height: number;
  centerX: number;
}

export function getShortsSafeZone(canvasW: number, canvasH: number): SafeZoneBox {
  const left = Math.round(canvasW * 0.08);
  const right = Math.round(canvasW * 0.84);
  const top = Math.round(canvasH * 0.11);
  const bottom = Math.round(canvasH * 0.77);
  return {
    left,
    right,
    top,
    bottom,
    width: right - left,
    height: bottom - top,
    centerX: Math.round((left + right) * 0.5),
  };
}

export function clampToShortsSafeZone(
  x: number,
  y: number,
  canvasW: number,
  canvasH: number
): [number, number] {
  const box = getShortsSafeZone(canvasW, canvasH);
  return [
    Math.min(box.right, Math.max(box.left, x)),
    Math.min(box.bottom, Math.max(box.top, y)),
  ];
}
