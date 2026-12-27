import * as THREE from 'three';
import type { ActorAction, CameraSpec, LookTarget, Shot } from '../types';
import { sampleActorPosition, sampleActorTangent } from './timeline';

const UP = new THREE.Vector3(0, 1, 0);

function actorForwardDir(action: ActorAction, shot: Shot, u: number): THREE.Vector3 {
  const tan = sampleActorTangent(action, u);
  if (tan) {
    return new THREE.Vector3(tan[0], 0, tan[2]);
  }
  if (action.face_towards) {
    const selfPos = sampleActorPosition(action, u);
    const tgt = resolveLookPoint(action.face_towards, shot, u);
    const dx = tgt[0] - selfPos[0];
    const dz = tgt[2] - selfPos[2];
    const len = Math.hypot(dx, dz);
    if (len > 0.01) {
      return new THREE.Vector3(dx / len, 0, dz / len);
    }
  }
  return new THREE.Vector3(0, 0, 1);
}

export function resolveLookPoint(
  target: LookTarget,
  shot: Shot,
  u: number
): [number, number, number] {
  if (Array.isArray(target)) return target;
  const other = shot.actors[target];
  if (other) {
    const p = sampleActorPosition(other, u);
    return [p[0], p[1] + 1.52, p[2]];
  }
  return [0, 1.5, 0];
}

/**
 * Mirrors Rust `studio_core::doctor::compute_camera_pose_and_fov` so SceneDoctor frustum checks
 * match the exact rendered Three.js 9:16 perspective frame (incl. custom `keyframes`).
 */
export function applyCameraRig(
  camera: THREE.PerspectiveCamera,
  camSpec: CameraSpec,
  shot: Shot,
  castHeights: Record<string, number>,
  shotIndex: number,
  localTime: number,
  u: number
): void {
  const pos = new THREE.Vector3(0, 1.5, -3);
  const look = new THREE.Vector3(0, 1.2, 0);
  let effectiveFov = camSpec.fov || 40;
  let usedKeyframes = false;

  if (camSpec.keyframes && camSpec.keyframes.length > 0) {
    usedKeyframes = true;
    const sorted = [...camSpec.keyframes].sort((a, b) => a.at_u - b.at_u);
    const uc = Math.min(1, Math.max(0, u));
    if (uc <= sorted[0].at_u || sorted.length === 1) {
      const kf = sorted[0];
      pos.set(kf.pos[0], kf.pos[1], kf.pos[2]);
      look.set(kf.look[0], kf.look[1], kf.look[2]);
      effectiveFov = kf.fov ?? effectiveFov;
    } else if (uc >= sorted[sorted.length - 1].at_u) {
      const kf = sorted[sorted.length - 1];
      pos.set(kf.pos[0], kf.pos[1], kf.pos[2]);
      look.set(kf.look[0], kf.look[1], kf.look[2]);
      effectiveFov = kf.fov ?? effectiveFov;
    } else {
      for (let i = 0; i < sorted.length - 1; i++) {
        const a = sorted[i];
        const b = sorted[i + 1];
        if (uc >= a.at_u && uc <= b.at_u) {
          const span = Math.max(1e-4, b.at_u - a.at_u);
          const rawT = Math.min(1, Math.max(0, (uc - a.at_u) / span));
          const k = rawT * rawT * (3 - 2 * rawT);
          pos.set(
            THREE.MathUtils.lerp(a.pos[0], b.pos[0], k),
            THREE.MathUtils.lerp(a.pos[1], b.pos[1], k),
            THREE.MathUtils.lerp(a.pos[2], b.pos[2], k)
          );
          look.set(
            THREE.MathUtils.lerp(a.look[0], b.look[0], k),
            THREE.MathUtils.lerp(a.look[1], b.look[1], k),
            THREE.MathUtils.lerp(a.look[2], b.look[2], k)
          );
          effectiveFov = THREE.MathUtils.lerp(a.fov ?? effectiveFov, b.fov ?? effectiveFov, k);
          break;
        }
      }
    }
  }

  const targetAction = shot.actors[camSpec.target];
  if (!usedKeyframes && targetAction) {
    const h = castHeights[camSpec.target] ?? 1.75;
    const baseArr = sampleActorPosition(targetAction, u);
    const base = new THREE.Vector3(baseArr[0], baseArr[1], baseArr[2]);
    const fwd = actorForwardDir(targetAction, shot, u);
    const right = new THREE.Vector3().crossVectors(fwd, UP).normalize();

    switch (camSpec.preset) {
      case 'follow_behind_low':
        pos.copy(base).addScaledVector(fwd, -2.55).addScaledVector(UP, h * 0.62).addScaledVector(right, 0.35);
        look.copy(base).addScaledVector(fwd, 0.4).addScaledVector(UP, h * 0.72);
        break;
      case 'close_up_tension':
        pos.copy(base).addScaledVector(fwd, 1.45).addScaledVector(right, 0.38).addScaledVector(UP, h * 0.88);
        look.copy(base).addScaledVector(UP, h * 0.84);
        break;
      case 'over_the_shoulder': {
        const secondary = camSpec.secondary_target ? shot.actors[camSpec.secondary_target] : undefined;
        const shArr = secondary
          ? sampleActorPosition(secondary, u)
          : [base.x + fwd.x * 1.8 - right.x * 0.55, base.y, base.z + fwd.z * 1.8 - right.z * 0.55];
        const sh = new THREE.Vector3(shArr[0], shArr[1], shArr[2]);
        const dir = new THREE.Vector3().subVectors(base, sh).normalize();
        const sRight = new THREE.Vector3().crossVectors(dir, UP).normalize();
        pos.copy(sh).addScaledVector(dir, -0.55).addScaledVector(sRight, 0.36).addScaledVector(UP, h * 0.86);
        look.copy(base).addScaledVector(UP, h * 0.82);
        break;
      }
      case 'low_angle_reveal':
        pos.copy(base).addScaledVector(fwd, 2.95).addScaledVector(right, -0.5).addScaledVector(UP, 0.45);
        look.copy(base).addScaledVector(UP, h * 0.68);
        break;
      case 'first_person_pov':
        pos.copy(base).addScaledVector(UP, h * 0.9).addScaledVector(fwd, 0.14);
        look.copy(pos).addScaledVector(fwd, 2.5).addScaledVector(UP, -0.08);
        break;
      case 'dolly_zoom_shock': {
        const dist = 2.6 - 0.9 * u;
        pos.copy(base).addScaledVector(fwd, dist).addScaledVector(UP, h * 0.8);
        look.copy(base).addScaledVector(UP, h * 0.82);
        break;
      }
      case 'orbit_dramatic': {
        const angle = -0.75 + 1.5 * u;
        const radius = 3.0;
        pos.set(base.x + Math.sin(angle) * radius, base.y + h * 0.72, base.z + Math.cos(angle) * radius);
        look.copy(base).addScaledVector(UP, h * 0.66);
        break;
      }
      default:
        pos.copy(base).addScaledVector(fwd, 2.8).addScaledVector(UP, h * 0.75);
        look.copy(base).addScaledVector(UP, h * 0.72);
        break;
    }
  }

  if (camSpec.offset) {
    pos.x += camSpec.offset[0];
    pos.y += camSpec.offset[1];
    pos.z += camSpec.offset[2];
  }

  // Deterministic harmonic handheld shake (100% reproducible across video frames)
  const shakeAmt = Math.max(0, Math.min(1, camSpec.shake || 0));
  if (shakeAmt > 0.001) {
    const s = shotIndex * 11.7 + 1.3;
    const t = localTime;
    const sx = (Math.sin(t * 2.7 + s) * 0.6 + Math.sin(t * 6.1 + s * 1.7) * 0.4) * 0.055 * shakeAmt;
    const sy = (Math.sin(t * 3.3 + s * 2.1) * 0.65 + Math.cos(t * 7.3 + s) * 0.35) * 0.045 * shakeAmt;
    pos.x += sx;
    pos.y += sy;
    look.x += sx * 0.45;
    look.y += sy * 0.45;
  }

  if (!usedKeyframes && camSpec.preset === 'dolly_zoom_shock') {
    effectiveFov = Math.min(82, effectiveFov + u * 24);
  }
  camera.fov = Math.min(110, Math.max(12, effectiveFov));
  camera.position.copy(pos);
  camera.lookAt(look);
  camera.updateProjectionMatrix();
  camera.updateMatrixWorld();
}
