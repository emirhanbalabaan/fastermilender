import * as THREE from 'three';

/**
 * Puts a prop GLB into the hands of a skinned actor and bends arms and fingers around it.
 *
 * Prop conventions: long tools have the working end at the origin and the shaft along +Y;
 * hanging props (lantern, bucket) have the handle at the origin and the body below it.
 * Actors face +Z, so their right hand is at -X.
 */
export type GripStyle = 'carry' | 'shoulder' | 'dig';

type Side = 'l' | 'r';
const V = (x: number, y: number, z: number): THREE.Vector3 => new THREE.Vector3(x, y, z);
const UP = V(0, 1, 0);

interface Arm {
  upper: THREE.Object3D;
  lower: THREE.Object3D;
  hand: THREE.Object3D;
  fingers: THREE.Object3D[][];
}

export interface HandRig {
  arms: Record<Side, Arm>;
  spine?: THREE.Object3D;
  touched: Map<THREE.Object3D, THREE.Quaternion>;
}

/** Understands Unreal/Quaternius (`upperarm_r`) and Mixamo (`RightArm`) bone names. */
export function findHandRig(model: THREE.Object3D): HandRig | null {
  const byName = new Map<string, THREE.Object3D>();
  model.traverse((o) => {
    const key = o.name.replace(/^mixamorig[:_]?/i, '').toLowerCase();
    if (key && !byName.has(key)) byName.set(key, o);
  });
  const pick = (...names: string[]) => names.map((n) => byName.get(n)).find(Boolean);
  const arm = (s: Side): Arm | null => {
    const side = s === 'l' ? 'left' : 'right';
    const upper = pick(`upperarm_${s}`, `${side}arm`);
    const lower = pick(`lowerarm_${s}`, `${side}forearm`);
    const hand = pick(`hand_${s}`, `${side}hand`);
    if (!upper || !lower || !hand) return null;
    const fingers = ['index', 'middle', 'ring', 'pinky'].map((f) =>
      [1, 2, 3].map((k) => pick(`${f}_0${k}_${s}`, `${side}hand${f}${k}`)).filter((b): b is THREE.Object3D => !!b)
    );
    return { upper, lower, hand, fingers };
  };
  const l = arm('l');
  const r = arm('r');
  return l && r ? { arms: { l, r }, spine: pick('spine_01', 'spine'), touched: new Map() } : null;
}

const worldPos = (o: THREE.Object3D): THREE.Vector3 => o.getWorldPosition(new THREE.Vector3());
const fromTo = (a: THREE.Vector3, b: THREE.Vector3): THREE.Quaternion =>
  new THREE.Quaternion().setFromUnitVectors(a.clone().normalize(), b.clone().normalize());

function turn(rig: HandRig, bone: THREE.Object3D, world: THREE.Quaternion): void {
  if (!rig.touched.has(bone)) rig.touched.set(bone, bone.quaternion.clone());
  const own = bone.getWorldQuaternion(new THREE.Quaternion());
  const parent = bone.parent!.getWorldQuaternion(new THREE.Quaternion());
  bone.quaternion.copy(parent.invert().multiply(world.clone().multiply(own)));
  bone.updateMatrixWorld(true);
}

/** Undoes the last grip. Must run before the next animation pose is applied. */
export function releaseHands(rig: HandRig): void {
  for (const [bone, q] of rig.touched) bone.quaternion.copy(q);
  rig.touched.clear();
}

/** Wrist to `target`, hand along `dir`, palm towards `palm`, fingers closed. World space. */
function grip(rig: HandRig, side: Side, target: THREE.Vector3, dir: THREE.Vector3, palm: THREE.Vector3): void {
  const arm = rig.arms[side];
  const other = rig.arms[side === 'l' ? 'r' : 'l'];
  const a = worldPos(arm.upper);
  const f = worldPos(arm.lower);
  const h = worldPos(arm.hand);
  const l1 = a.distanceTo(f);
  const l2 = f.distanceTo(h);
  const d = Math.min(a.distanceTo(target), (l1 + l2) * 0.995);
  const n = target.clone().sub(a).normalize();
  const x = (l1 * l1 - l2 * l2 + d * d) / (2 * d);
  const lift = Math.sqrt(Math.max(0, l1 * l1 - x * x));
  const outwards = a.clone().sub(worldPos(other.upper)).normalize();
  const pole = V(0, -1, 0).addScaledVector(outwards, 0.55);
  pole.addScaledVector(n, -pole.dot(n)).normalize();
  const elbow = a.clone().addScaledVector(n, x).addScaledVector(pole, lift);
  const wrist = a.clone().addScaledVector(n, d);
  turn(rig, arm.upper, fromTo(f.sub(a), elbow.sub(a)));
  const lower = worldPos(arm.lower);
  turn(rig, arm.lower, fromTo(worldPos(arm.hand).sub(lower), wrist.sub(lower)));

  const [index, middle, , pinky] = arm.fingers;
  if (!index[0] || !middle[0] || !pinky[0]) return;
  const fz = dir.clone().normalize();
  const fn = palm.clone().addScaledVector(fz, -palm.dot(fz)).normalize();
  const across = side === 'l' ? fn.clone().cross(fz) : fz.clone().cross(fn);
  const cz = worldPos(middle[0]).sub(worldPos(arm.hand)).normalize();
  const cs = worldPos(index[0]).sub(worldPos(pinky[0]));
  cs.addScaledVector(cz, -cs.dot(cz)).normalize();
  const now = new THREE.Matrix4().makeBasis(cs, cz.clone().cross(cs), cz);
  const want = new THREE.Matrix4().makeBasis(across, fz.clone().cross(across), fz);
  turn(rig, arm.hand, new THREE.Quaternion().setFromRotationMatrix(want.multiply(now.transpose())));

  for (const finger of arm.fingers) {
    finger.forEach((bone, k) => {
      const child = bone.children.find((c) => (c as THREE.Bone).isBone);
      if (!child) return;
      const angle = [0.75, 1.9, 2.7][k];
      const to = fz.clone().multiplyScalar(Math.cos(angle)).addScaledVector(fn, Math.sin(angle));
      turn(rig, bone, fromTo(worldPos(child).sub(worldPos(bone)), to));
    });
  }
}

const smooth = (a: number, b: number, x: number): number => THREE.MathUtils.smoothstep(x, a, b);

/** Poses `prop` (a child of `root`) and the arms. `cycle` is the walk phase or, for digging, seconds. */
export function holdProp(
  rig: HandRig,
  root: THREE.Object3D,
  prop: THREE.Object3D,
  style: GripStyle,
  heightMeters: number,
  cycle: number
): void {
  const k = heightMeters / 1.78;
  const local = (x: number, y: number, z: number): THREE.Vector3 => V(x * k, y * k, z * k);
  const dirWorld = (v: THREE.Vector3): THREE.Vector3 => v.clone().transformDirection(root.matrixWorld);
  const toWorld = (v: THREE.Vector3): THREE.Vector3 => v.clone().applyMatrix4(root.matrixWorld);
  /** Wrist sits behind the fist: 9 cm back along the hand and 3 cm off the palm. */
  const hold = (side: Side, at: THREE.Vector3, dir: THREE.Vector3, palm: THREE.Vector3): void =>
    grip(rig, side, toWorld(at.clone().addScaledVector(dir.clone().normalize(), -0.09 * k).addScaledVector(palm.clone().normalize(), -0.03 * k)), dirWorld(dir), dirWorld(palm));

  root.updateMatrixWorld(true);
  const length = (prop.userData.shaftLength as number | undefined) ?? 1.2;

  if (style === 'carry') {
    const swing = Math.sin(cycle) * 0.05;
    const at = local(-0.29, 0.74, 0.04 + swing);
    prop.position.copy(at);
    prop.quaternion.setFromEuler(new THREE.Euler(-swing * 1.6, 0, 0));
    hold('r', at, V(0, -1, 0.08), V(1, 0, 0));
    return;
  }

  if (style === 'shoulder') {
    const at = local(-0.17, 1.2 + Math.sin(cycle * 2) * 0.008, 0.27);
    const shaft = local(-0.2, 1.545, -0.02).sub(at).normalize();
    // Hand near the free end, working end up behind the shoulder.
    const reach = length - 0.22;
    prop.position.copy(at).addScaledVector(shaft, reach);
    prop.quaternion.setFromUnitVectors(UP, shaft.clone().negate());
    const dir = V(0, 0.45, 1);
    dir.addScaledVector(shaft, -dir.dot(shaft)).normalize();
    hold('r', at, dir, shaft.clone().cross(dir));
    return;
  }

  // Dig: thrust, lift and toss, return. One stroke takes 2.4 seconds.
  const p = (((cycle / 2.4) % 1) + 1) % 1;
  const out = smooth(0.12, 0.42, p) - smooth(0.68, 1, p);
  const lift = smooth(0.34, 0.56, p) - smooth(0.7, 0.95, p);
  if (rig.spine) {
    const axis = dirWorld(V(1, 0, 0));
    turn(rig, rig.spine, new THREE.Quaternion().setFromAxisAngle(axis, 0.3 + 0.16 * out - 0.12 * lift));
  }
  const mix = THREE.MathUtils.lerp;
  const tip = local(mix(-0.06, -0.1, out), mix(-0.02, 0.0, out) + 0.34 * lift, mix(0.46, 0.94, out));
  const top = local(mix(0.02, 0.15, out), mix(1.14, 0.98, out), mix(0.34, 0.26, out));
  const shaft = top.sub(tip).normalize();
  prop.position.copy(tip);
  prop.quaternion.setFromUnitVectors(UP, shaft);
  for (const [side, share] of [['r', 0.76], ['l', 0.94]] as const) {
    const s = side === 'l' ? 1 : -1;
    const at = tip.clone().addScaledVector(shaft, length * share);
    hold(side, at, V(-s, 0, 0.75), V(s * 0.8, 0, 1));
  }
}

/** Default grip when the story does not name one: things that hang are carried, long tools are shouldered. */
export function defaultGrip(prop: THREE.Object3D): GripStyle {
  const box = new THREE.Box3().setFromObject(prop);
  return box.min.y < -0.08 ? 'carry' : 'shoulder';
}
