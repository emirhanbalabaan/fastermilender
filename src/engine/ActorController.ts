import * as THREE from 'three';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import { DRACOLoader } from 'three/examples/jsm/loaders/DRACOLoader.js';
import { KTX2Loader } from 'three/examples/jsm/loaders/KTX2Loader.js';
import type { ActorAction, CastMember, LookTarget, Shot } from '../types';
import { resolveLookPoint } from './CameraRig';
import { applyMicroTexturesToObject } from './MicroTextures';
import { applyClothSurfaces } from './RealisticLook';
import { defaultGrip, findHandRig, holdProp, releaseHands, type GripStyle, type HandRig } from './HandTools';
import {
  computeBeatBlend,
  computeStridePhase,
  sampleActorPosition,
  sampleActorTangent,
  solveTwoBoneArmIK,
} from './timeline';

export interface RigNodes {
  hips?: THREE.Object3D;
  chest?: THREE.Object3D;
  neck?: THREE.Object3D;
  head?: THREE.Object3D;
  leftArm?: THREE.Object3D;
  rightArm?: THREE.Object3D;
  leftForearm?: THREE.Object3D;
  rightForearm?: THREE.Object3D;
  leftHand?: THREE.Object3D;
  rightHand?: THREE.Object3D;
  leftLeg?: THREE.Object3D;
  rightLeg?: THREE.Object3D;
  leftEye?: THREE.Object3D;
  rightEye?: THREE.Object3D;
  leftBrow?: THREE.Object3D;
  rightBrow?: THREE.Object3D;
  jaw?: THREE.Object3D;
}

export interface PropHandles {
  flashlight: THREE.Group;
  phoneGlow: THREE.Group;
}

export interface LoadedActor {
  id: string;
  heightMeters: number;
  root: THREE.Group;
  model: THREE.Object3D;
  rig: RigNodes;
  morphMeshes: THREE.Mesh[];
  props?: PropHandles;
  handRig: HandRig | null;
  handProps: Map<string, THREE.Object3D>;
  restRotations: Map<THREE.Object3D, THREE.Euler>;
  restPositions: Map<THREE.Object3D, THREE.Vector3>;
  restScales: Map<THREE.Object3D, THREE.Vector3>;
  mixer?: THREE.AnimationMixer;
  clips: Map<string, THREE.AnimationClip>;
}

interface FacialWeights {
  browY: number;
  browRotZ: number;
  eyeScaleY: number;
  jawScaleY: number;
  jawY: number;
}

function getExpressionPreset(name: string): FacialWeights {
  switch (name.toLowerCase()) {
    case 'fear_wide':
      return { browY: 0.014, browRotZ: -0.22, eyeScaleY: 1.48, jawScaleY: 1.55, jawY: -0.008 };
    case 'suspicious_squint':
      return { browY: -0.01, browRotZ: 0.24, eyeScaleY: 0.62, jawScaleY: 0.72, jawY: 0.002 };
    case 'shock_gasp':
      return { browY: 0.02, browRotZ: -0.14, eyeScaleY: 1.62, jawScaleY: 2.35, jawY: -0.018 };
    case 'relief':
      return { browY: 0.004, browRotZ: -0.06, eyeScaleY: 0.88, jawScaleY: 1.1, jawY: -0.002 };
    default:
      return { browY: 0, browRotZ: 0, eyeScaleY: 1.0, jawScaleY: 1.0, jawY: 0 };
  }
}

function lerpFacial(a: FacialWeights, b: FacialWeights, t: number): FacialWeights {
  const l = THREE.MathUtils.lerp;
  return {
    browY: l(a.browY, b.browY, t),
    browRotZ: l(a.browRotZ, b.browRotZ, t),
    eyeScaleY: l(a.eyeScaleY, b.eyeScaleY, t),
    jawScaleY: l(a.jawScaleY, b.jawScaleY, t),
    jawY: l(a.jawY, b.jawY, t),
  };
}

interface ProceduralPose {
  hipsYOffset: number;
  hipsRotY: number;
  chestRotX: number;
  chestRotY: number;
  headRotX: number;
  headRotY: number;
  leftArmRotX: number;
  leftArmRotZ: number;
  rightArmRotX: number;
  rightArmRotZ: number;
  leftForearmRotX: number;
  rightForearmRotX: number;
  leftLegRotX: number;
  rightLegRotX: number;
}

function zeroPose(): ProceduralPose {
  return {
    hipsYOffset: 0,
    hipsRotY: 0,
    chestRotX: 0,
    chestRotY: 0,
    headRotX: 0,
    headRotY: 0,
    leftArmRotX: 0,
    leftArmRotZ: 0,
    rightArmRotX: 0,
    rightArmRotZ: 0,
    leftForearmRotX: 0,
    rightForearmRotX: 0,
    leftLegRotX: 0,
    rightLegRotX: 0,
  };
}

function evalProceduralPose(
  animName: string,
  action: ActorAction,
  localTime: number,
  u: number
): ProceduralPose {
  const p = zeroPose();
  const { phaseRad } = computeStridePhase(
    action,
    u,
    animName.startsWith('run') ? 1.85 : animName === 'walk_cautious' ? 1.15 : 1.35
  );
  const breath = Math.sin(localTime * 2.1) * 0.018;

  if (animName === 'walk_cautious' || animName === 'walk_normal' || animName === 'run_panic') {
    const amp = animName === 'run_panic' ? 0.78 : animName === 'walk_cautious' ? 0.36 : 0.5;
    const swing = Math.sin(phaseRad);
    p.hipsYOffset = Math.abs(Math.sin(phaseRad)) * (animName === 'run_panic' ? 0.08 : 0.032);
    p.hipsRotY = swing * 0.08;
    p.chestRotX = animName === 'run_panic' ? 0.22 : animName === 'walk_cautious' ? 0.11 : 0.04;
    p.chestRotY = -swing * 0.12;
    p.leftLegRotX = swing * amp;
    p.rightLegRotX = -swing * amp;
    p.leftArmRotX = -swing * amp * 0.65;
    p.rightArmRotX = swing * amp * 0.65;
    p.leftForearmRotX = animName === 'run_panic' ? -1.15 : -0.25 - Math.max(0, swing) * 0.28;
    p.rightForearmRotX = animName === 'run_panic' ? -1.15 : -0.25 - Math.max(0, -swing) * 0.28;
  } else if (animName === 'step_back_shock') {
    const recoil = Math.sin(Math.min(1, u * 1.4) * Math.PI * 0.5);
    p.chestRotX = -0.18 * recoil + breath;
    p.leftArmRotX = -0.95 * recoil;
    p.leftArmRotZ = 0.25 * recoil;
    p.rightArmRotX = -0.88 * recoil;
    p.rightArmRotZ = -0.25 * recoil;
    p.leftForearmRotX = -0.75 * recoil;
    p.rightForearmRotX = -0.75 * recoil;
    p.leftLegRotX = -0.28 * Math.sin(phaseRad);
    p.rightLegRotX = 0.28 * Math.sin(phaseRad);
  } else if (animName === 'look_around') {
    p.chestRotX = 0.05 + breath;
    p.chestRotY = Math.sin(localTime * 1.35) * 0.18;
    p.headRotY = Math.sin(localTime * 2.15) * 0.42;
    p.headRotX = Math.sin(localTime * 1.1) * 0.08;
    p.leftArmRotX = -0.15 + breath;
    p.rightArmRotX = -0.22 - breath;
    p.leftForearmRotX = -0.22;
    p.rightForearmRotX = -0.28;
  } else if (animName === 'kneel_inspect') {
    p.hipsYOffset = -0.36;
    p.chestRotX = 0.38;
    p.leftLegRotX = -0.65;
    p.rightLegRotX = -0.35;
    p.rightArmRotX = -0.65;
    p.rightForearmRotX = -0.35;
  } else if (animName === 'reach_out') {
    const reach = Math.min(1, u * 1.5);
    p.chestRotX = 0.14 * reach;
    p.rightArmRotX = -1.25 * reach;
    p.rightForearmRotX = -0.18 * reach;
    p.leftArmRotX = 0.1 * reach;
  } else {
    p.chestRotX = 0.04 + breath;
    p.headRotX = breath * 0.6;
    p.leftArmRotZ = 0.06;
    p.rightArmRotZ = -0.06;
    p.leftForearmRotX = -0.14;
    p.rightForearmRotX = -0.14;
  }
  return p;
}

function lerpPose(a: ProceduralPose, b: ProceduralPose, t: number): ProceduralPose {
  const l = THREE.MathUtils.lerp;
  return {
    hipsYOffset: l(a.hipsYOffset, b.hipsYOffset, t),
    hipsRotY: l(a.hipsRotY, b.hipsRotY, t),
    chestRotX: l(a.chestRotX, b.chestRotX, t),
    chestRotY: l(a.chestRotY, b.chestRotY, t),
    headRotX: l(a.headRotX, b.headRotX, t),
    headRotY: l(a.headRotY, b.headRotY, t),
    leftArmRotX: l(a.leftArmRotX, b.leftArmRotX, t),
    leftArmRotZ: l(a.leftArmRotZ, b.leftArmRotZ, t),
    rightArmRotX: l(a.rightArmRotX, b.rightArmRotX, t),
    rightArmRotZ: l(a.rightArmRotZ, b.rightArmRotZ, t),
    leftForearmRotX: l(a.leftForearmRotX, b.leftForearmRotX, t),
    rightForearmRotX: l(a.rightForearmRotX, b.rightForearmRotX, t),
    leftLegRotX: l(a.leftLegRotX, b.leftLegRotX, t),
    rightLegRotX: l(a.rightLegRotX, b.rightLegRotX, t),
  };
}

function injectWrapSssShader(material: THREE.MeshStandardMaterial): void {
  material.onBeforeCompile = (shader) => {
    shader.fragmentShader = shader.fragmentShader.replace(
      '#include <lights_fragment_end>',
      `
      #include <lights_fragment_end>
      vec3 sssTint = vec3(0.95, 0.36, 0.24);
      float rimFactor = pow(1.0 - clamp(abs(dot(normalize(normal), normalize(vViewPosition))), 0.0, 1.0), 2.5);
      reflectedLight.directDiffuse += diffuseColor.rgb * sssTint * rimFactor * 0.22;
      `
    );
  };
  material.customProgramCacheKey = () => 'fastermilender-wrap-sss-v1';
  material.needsUpdate = true;
}

function detectRigNodes(root: THREE.Object3D): RigNodes {
  const rig: RigNodes = {};
  root.traverse((obj) => {
    const n = obj.name.replace(/^mixamorig:?/i, '').toLowerCase();
    if (!rig.hips && (n.includes('hips') || n.includes('pelvis'))) rig.hips = obj;
    if (!rig.chest && (n.includes('chest') || n.includes('spine2') || n === 'spine')) rig.chest = obj;
    if (!rig.neck && n.includes('neck')) rig.neck = obj;
    if (!rig.head && n === 'head') rig.head = obj;
    if (!rig.leftArm && (n === 'leftarm' || n.includes('leftupperarm'))) rig.leftArm = obj;
    if (!rig.rightArm && (n === 'rightarm' || n.includes('rightupperarm'))) rig.rightArm = obj;
    if (!rig.leftForearm && n === 'leftforearm') rig.leftForearm = obj;
    if (!rig.rightForearm && n === 'rightforearm') rig.rightForearm = obj;
    if (!rig.leftHand && n === 'lefthand') rig.leftHand = obj;
    if (!rig.rightHand && n === 'righthand') rig.rightHand = obj;
    if (!rig.leftLeg && (n === 'leftleg' || n.includes('leftupleg'))) rig.leftLeg = obj;
    if (!rig.rightLeg && (n === 'rightleg' || n.includes('rightupleg'))) rig.rightLeg = obj;
    if (!rig.leftEye && n === 'lefteye') rig.leftEye = obj;
    if (!rig.rightEye && n === 'righteye') rig.rightEye = obj;
    if (!rig.leftBrow && n === 'leftbrow') rig.leftBrow = obj;
    if (!rig.rightBrow && n === 'rightbrow') rig.rightBrow = obj;
    if (!rig.jaw && n === 'jaw') rig.jaw = obj;
  });
  return rig;
}

function buildHandProps(): PropHandles {
  const flashlight = new THREE.Group();
  const body = new THREE.Mesh(
    new THREE.CylinderGeometry(0.025, 0.022, 0.19, 12),
    new THREE.MeshStandardMaterial({ color: 0x1e242e, roughness: 0.32, metalness: 0.88 })
  );
  body.rotation.x = Math.PI * 0.5;
  flashlight.add(body);

  const lens = new THREE.Mesh(
    new THREE.CircleGeometry(0.023, 12),
    new THREE.MeshBasicMaterial({ color: 0xfff3d1 })
  );
  lens.position.set(0, 0, 0.097);
  flashlight.add(lens);

  const spot = new THREE.SpotLight(0xffefc9, 15.0, 10.0, Math.PI * 0.18, 0.55, 1.35);
  spot.position.set(0, 0, 0.1);
  spot.target.position.set(0, 0, 3.5);
  flashlight.add(spot, spot.target);

  const coneGeo = new THREE.ConeGeometry(0.85, 3.2, 20, 1, true);
  coneGeo.translate(0, -1.6, 0);
  coneGeo.rotateX(-Math.PI * 0.5);
  const coneMat = new THREE.ShaderMaterial({
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
    side: THREE.DoubleSide,
    uniforms: { uColor: { value: new THREE.Color(0xffe9b5) } },
    vertexShader: `
      varying vec2 vUv;
      void main() {
        vUv = uv;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }
    `,
    fragmentShader: `
      uniform vec3 uColor;
      varying vec2 vUv;
      void main() {
        float fade = smoothstep(0.0, 0.9, vUv.y) * smoothstep(1.0, 0.92, vUv.y);
        gl_FragColor = vec4(uColor, fade * 0.2);
      }
    `,
  });
  const cone = new THREE.Mesh(coneGeo, coneMat);
  cone.position.set(0, 0, 0.1);
  flashlight.add(cone);
  flashlight.position.set(0, -0.52, 0.08);
  flashlight.rotation.x = Math.PI * 0.45;
  flashlight.visible = false;

  const phoneGlow = new THREE.Group();
  const phoneBody = new THREE.Mesh(
    new THREE.BoxGeometry(0.075, 0.145, 0.012),
    new THREE.MeshStandardMaterial({ color: 0x0b0e14, metalness: 0.85, roughness: 0.18 })
  );
  const screen = new THREE.Mesh(
    new THREE.PlaneGeometry(0.066, 0.132),
    new THREE.MeshBasicMaterial({ color: 0x7dd3fc })
  );
  screen.position.set(0, 0, 0.007);
  const phoneLight = new THREE.PointLight(0x7dd3fc, 2.8, 3.0, 1.7);
  phoneLight.position.set(0, 0.03, 0.14);
  phoneGlow.add(phoneBody, screen, phoneLight);
  phoneGlow.position.set(0, -0.52, 0.08);
  phoneGlow.rotation.set(Math.PI * 0.3, Math.PI, 0);
  phoneGlow.visible = false;

  return { flashlight, phoneGlow };
}

function normalizeClipTracks(clip: THREE.AnimationClip): THREE.AnimationClip {
  const cloned = clip.clone();
  for (const track of cloned.tracks) {
    track.name = track.name.replace(/^mixamorig:?/i, '');
  }
  return cloned;
}

export class ActorController {
  private gltfLoader: GLTFLoader;
  private ktx2Loader?: KTX2Loader;
  private dracoLoader?: DRACOLoader;
  private externalClips = new Map<string, THREE.AnimationClip>();

  constructor(renderer: THREE.WebGLRenderer) {
    this.gltfLoader = new GLTFLoader();
    try {
      this.dracoLoader = new DRACOLoader();
      this.dracoLoader.setDecoderPath('/draco/');
      this.gltfLoader.setDRACOLoader(this.dracoLoader);
      this.ktx2Loader = new KTX2Loader();
      this.ktx2Loader.setTranscoderPath('/basis/');
      this.ktx2Loader.detectSupport(renderer);
      this.gltfLoader.setKTX2Loader(this.ktx2Loader);
    } catch {
      // Optional transcoder paths
    }
  }

  async loadExternalAnimations(
    animMap: Record<string, string> | undefined,
    assetBaseUrl: string
  ): Promise<void> {
    if (!animMap) return;
    for (const [key, rel] of Object.entries(animMap)) {
      const k = key.toLowerCase();
      if (this.externalClips.has(k)) continue;
      try {
        const gltf = await this.gltfLoader.loadAsync(`${assetBaseUrl}/${rel.replace(/^\/+/, '')}`);
        for (const clip of gltf.animations) {
          this.externalClips.set(clip.name.toLowerCase(), normalizeClipTracks(clip));
        }
        if (gltf.animations.length > 0 && !this.externalClips.has(k)) {
          this.externalClips.set(k, normalizeClipTracks(gltf.animations[0]));
        }
      } catch {
        // Fallback to procedural rig cleanly
      }
    }
  }

  async loadActor(id: string, spec: CastMember, url: string): Promise<LoadedActor> {
    const gltf = await this.gltfLoader.loadAsync(url);
    const model = gltf.scene;

    const box = new THREE.Box3().setFromObject(model);
    const size = new THREE.Vector3();
    box.getSize(size);
    const targetH = Math.max(0.5, spec.height_meters || 1.75);
    const scaleFactor = size.y > 0.001 ? targetH / size.y : 1.0;
    model.scale.setScalar(scaleFactor);
    model.updateMatrixWorld(true);
    const scaledBox = new THREE.Box3().setFromObject(model);
    model.position.y -= scaledBox.min.y;

    applyMicroTexturesToObject(model);
    applyClothSurfaces(model);

    const morphMeshes: THREE.Mesh[] = [];
    model.traverse((obj) => {
      if (obj instanceof THREE.Mesh) {
        obj.userData.actorId = id;
        obj.castShadow = true;
        obj.receiveShadow = true;
        if (obj.morphTargetDictionary && obj.morphTargetInfluences) {
          morphMeshes.push(obj);
        }
        const mats = Array.isArray(obj.material) ? obj.material : [obj.material];
        for (const m of mats) {
          if (m instanceof THREE.MeshStandardMaterial) {
            const matName = m.name.toLowerCase();
            if (matName.includes('skin') || matName.includes('face') || matName.includes('head')) {
              if (spec.tint) m.color.set(spec.tint);
              injectWrapSssShader(m);
            } else if (matName.includes('eye')) {
              m.roughness = 0.04;
              m.metalness = 0.35;
              m.envMapIntensity = 1.4;
            }
          }
        }
      }
    });

    const root = new THREE.Group();
    root.name = `actor_${id}`;
    root.userData.actorId = id;
    root.add(model);

    const rig = detectRigNodes(model);
    let props: PropHandles | undefined;
    if (rig.rightArm) {
      props = buildHandProps();
      rig.rightArm.add(props.flashlight, props.phoneGlow);
    }

    const restRotations = new Map<THREE.Object3D, THREE.Euler>();
    const restPositions = new Map<THREE.Object3D, THREE.Vector3>();
    const restScales = new Map<THREE.Object3D, THREE.Vector3>();
    for (const node of Object.values(rig)) {
      if (node) {
        restRotations.set(node, node.rotation.clone());
        restPositions.set(node, node.position.clone());
        restScales.set(node, node.scale.clone());
      }
    }

    const clips = new Map<string, THREE.AnimationClip>();
    for (const clip of gltf.animations) {
      clips.set(clip.name.toLowerCase(), normalizeClipTracks(clip));
    }
    const mixer = new THREE.AnimationMixer(model);

    return {
      id,
      heightMeters: targetH,
      root,
      model,
      rig,
      morphMeshes,
      props,
      handRig: findHandRig(model),
      handProps: new Map(),
      restRotations,
      restPositions,
      restScales,
      mixer,
      clips,
    };
  }

  /** Loads a hand prop model once per actor. */
  async loadHandProp(actor: LoadedActor, file: string, url: string): Promise<void> {
    if (actor.handProps.has(file)) return;
    const prop = (await this.gltfLoader.loadAsync(url)).scene;
    prop.userData.shaftLength = new THREE.Box3().setFromObject(prop).max.y;
    prop.userData.defaultGrip = defaultGrip(prop);
    prop.visible = false;
    prop.traverse((o) => {
      if (o instanceof THREE.Mesh) o.castShadow = o.receiveShadow = true;
      o.userData.actorId = actor.id;
    });
    applyMicroTexturesToObject(prop);
    actor.root.add(prop);
    actor.handProps.set(file, prop);
    if (!actor.handRig) console.warn(`Actor "${actor.id}" has no arm bones, "${file}" cannot be held.`);
  }

  updateActor(
    actor: LoadedActor,
    action: ActorAction,
    shot: Shot,
    localTime: number,
    u: number,
    resolveWorldPoint?: (target: LookTarget, shot: Shot, u: number) => [number, number, number] | null
  ): void {
    if (actor.handRig) releaseHands(actor.handRig);
    this.poseActor(actor, action, shot, localTime, u, resolveWorldPoint);
    for (const [file, prop] of actor.handProps) {
      prop.visible = file === action.prop && actor.handRig !== null;
      if (!prop.visible) continue;
      const grip = (action.grip ?? prop.userData.defaultGrip) as GripStyle;
      const cycle = grip === 'dig' ? localTime : action.move ? computeStridePhase(action, u, 1.25).phaseRad : 0;
      holdProp(actor.handRig!, actor.root, prop, grip, actor.heightMeters, cycle);
    }
  }

  private poseActor(
    actor: LoadedActor,
    action: ActorAction,
    shot: Shot,
    localTime: number,
    u: number,
    resolveWorldPoint?: (target: LookTarget, shot: Shot, u: number) => [number, number, number] | null
  ): void {
    const pos = sampleActorPosition(action, u);
    actor.root.position.set(pos[0], pos[1], pos[2]);

    let yaw = 0;
    if (action.face_towards) {
      const tgt = resolveWorldPoint?.(action.face_towards, shot, u) ?? resolveLookPoint(action.face_towards, shot, u);
      yaw = Math.atan2(tgt[0] - pos[0], tgt[2] - pos[2]);
    } else {
      const tan = sampleActorTangent(action, u);
      if (tan) yaw = Math.atan2(tan[0], tan[2]);
    }
    actor.root.rotation.set(0, yaw, 0);

    for (const [node, rot] of actor.restRotations.entries()) node.rotation.copy(rot);
    for (const [node, p] of actor.restPositions.entries()) node.position.copy(p);
    for (const [node, sc] of actor.restScales.entries()) node.scale.copy(sc);

    // Prop models are handled by HandTools after the pose
    const propKind = action.prop?.endsWith('.glb') ? '' : (action.prop ?? '').toLowerCase();
    if (actor.props) {
      actor.props.flashlight.visible = propKind === 'flashlight';
      actor.props.phoneGlow.visible = propKind === 'phone_glow';
    }

    const blend = computeBeatBlend(action, localTime, 0.28);
    const prevClip = actor.clips.get(blend.prevAnim) ?? this.externalClips.get(blend.prevAnim);
    const nextClip =
      actor.clips.get(blend.nextAnim) ??
      this.externalClips.get(blend.nextAnim) ??
      (actor.clips.size > 0 ? actor.clips.values().next().value : undefined);

    // Deterministic dual-clip crossfade when glTF AnimationClips match
    if (actor.mixer && nextClip && blend.prevAnim !== blend.nextAnim && prevClip && prevClip !== nextClip) {
      actor.mixer.stopAllAction();
      const aPrev = actor.mixer.clipAction(prevClip);
      const aNext = actor.mixer.clipAction(nextClip);
      aPrev.enabled = true;
      aNext.enabled = true;
      aPrev.setEffectiveWeight(1 - blend.blendWeight);
      aNext.setEffectiveWeight(blend.blendWeight);
      aPrev.play();
      aNext.play();
      actor.mixer.setTime(localTime % Math.max(0.05, nextClip.duration));
      return;
    } else if (actor.mixer && nextClip) {
      actor.mixer.stopAllAction();
      const clipAction = actor.mixer.clipAction(nextClip);
      clipAction.setEffectiveWeight(1.0);
      clipAction.play();
      const stride = computeStridePhase(action, u, blend.nextAnim.startsWith('run') ? 1.9 : 1.25);
      const t =
        action.move && stride.distanceTraveled > 0.01
          ? (stride.distanceTraveled / 1.25) * nextClip.duration
          : localTime;
      actor.mixer.setTime(t % Math.max(0.05, nextClip.duration));
      return;
    }

    // Smooth deterministic dual-pose crossfade on procedural rig
    const poseA = evalProceduralPose(blend.prevAnim, action, localTime, u);
    const poseB = evalProceduralPose(blend.nextAnim, action, localTime, u);
    const pose = blend.prevAnim === blend.nextAnim ? poseB : lerpPose(poseA, poseB, blend.blendWeight);

    const { rig } = actor;
    if (rig.hips) {
      rig.hips.position.y = actor.restPositions.get(rig.hips)!.y + pose.hipsYOffset;
      rig.hips.rotation.y = pose.hipsRotY;
    }
    if (rig.chest) {
      rig.chest.rotation.x = pose.chestRotX;
      rig.chest.rotation.y = pose.chestRotY;
    }
    if (rig.head) {
      rig.head.rotation.x = pose.headRotX;
      rig.head.rotation.y = pose.headRotY;
    }
    if (rig.leftLeg) rig.leftLeg.rotation.x = pose.leftLegRotX;
    if (rig.rightLeg) rig.rightLeg.rotation.x = pose.rightLegRotX;
    if (rig.leftArm) {
      rig.leftArm.rotation.x = pose.leftArmRotX;
      rig.leftArm.rotation.z = pose.leftArmRotZ;
    }
    if (rig.leftForearm) {
      rig.leftForearm.rotation.x = pose.leftForearmRotX;
    }
    if (rig.rightArm && propKind === '') {
      rig.rightArm.rotation.x = pose.rightArmRotX;
      rig.rightArm.rotation.z = pose.rightArmRotZ;
      if (rig.rightForearm) rig.rightForearm.rotation.x = pose.rightForearmRotX;
    }

    const breath = Math.sin(localTime * 2.1) * 0.018;
    if (rig.rightArm && propKind === 'flashlight') {
      rig.rightArm.rotation.x = -1.32 + Math.sin(localTime * 1.9) * 0.05;
      rig.rightArm.rotation.y = Math.sin(localTime * 1.2) * 0.12;
      if (rig.rightForearm) rig.rightForearm.rotation.x = -0.22;
    } else if (rig.rightArm && propKind === 'phone_glow') {
      rig.rightArm.rotation.x = -1.12 + breath * 0.5;
      rig.rightArm.rotation.z = -0.18;
      if (rig.rightForearm) rig.rightForearm.rotation.x = -0.45;
    }

    // 2-bone analytical arm IK reaching toward stage nodes (e.g. DoorHandle, MonitorCenter)
    if (blend.reachTarget && blend.reachWeight > 0.01) {
      const targetWorld =
        resolveWorldPoint?.(blend.reachTarget, shot, u) ?? resolveLookPoint(blend.reachTarget, shot, u);
      const useRight = propKind === '';
      const armNode = useRight ? rig.rightArm : rig.leftArm;
      const forearmNode = useRight ? rig.rightForearm : rig.leftForearm;
      if (armNode) {
        actor.root.updateMatrixWorld(true);
        const shoulderWorld = new THREE.Vector3();
        armNode.getWorldPosition(shoulderWorld);
        const deltaWorld = new THREE.Vector3(
          targetWorld[0] - shoulderWorld.x,
          targetWorld[1] - shoulderWorld.y,
          targetWorld[2] - shoulderWorld.z
        );
        const invYaw = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 1, 0), -yaw);
        deltaWorld.applyQuaternion(invYaw);
        const ik = solveTwoBoneArmIK(
          [deltaWorld.x, deltaWorld.y, deltaWorld.z],
          0.27 * (actor.heightMeters / 1.75),
          0.28 * (actor.heightMeters / 1.75)
        );
        const w = blend.reachWeight;
        armNode.rotation.x = THREE.MathUtils.lerp(armNode.rotation.x, ik.armRotX, w);
        armNode.rotation.y = THREE.MathUtils.lerp(armNode.rotation.y, ik.armRotY, w);
        armNode.rotation.z = THREE.MathUtils.lerp(armNode.rotation.z, ik.armRotZ, w);
        if (forearmNode) {
          forearmNode.rotation.x = THREE.MathUtils.lerp(forearmNode.rotation.x, ik.forearmRotX, w);
        }
      }
    }

    // Silent-story facial expression blending (brows, eyes, jaw + optional ARKit morph targets)
    const exprA = getExpressionPreset(blend.prevExpression);
    const exprB = getExpressionPreset(blend.nextExpression);
    const expr =
      blend.prevExpression === blend.nextExpression ? exprB : lerpFacial(exprA, exprB, blend.blendWeight);

    const blinkCycle = (localTime + actor.id.length * 0.9) % 3.4;
    let blinkMult = 1.0;
    if (blinkCycle > 3.24) {
      const s = blinkCycle < 3.32 ? 1.0 - (blinkCycle - 3.24) / 0.08 : (blinkCycle - 3.32) / 0.08;
      blinkMult = Math.max(0.08, s);
    }

    if (rig.leftEye) rig.leftEye.scale.y = expr.eyeScaleY * blinkMult;
    if (rig.rightEye) rig.rightEye.scale.y = expr.eyeScaleY * blinkMult;
    if (rig.leftBrow) {
      rig.leftBrow.position.y = actor.restPositions.get(rig.leftBrow)!.y + expr.browY;
      rig.leftBrow.rotation.z = expr.browRotZ;
    }
    if (rig.rightBrow) {
      rig.rightBrow.position.y = actor.restPositions.get(rig.rightBrow)!.y + expr.browY;
      rig.rightBrow.rotation.z = -expr.browRotZ;
    }
    if (rig.jaw) {
      rig.jaw.position.y = actor.restPositions.get(rig.jaw)!.y + expr.jawY;
      rig.jaw.scale.y = expr.jawScaleY;
    }

    // External GLB ARKit morph target support (if present on imported model)
    for (const mesh of actor.morphMeshes) {
      const dict = mesh.morphTargetDictionary!;
      const inf = mesh.morphTargetInfluences!;
      for (const [key, idx] of Object.entries(dict)) {
        const lk = key.toLowerCase();
        if (lk.includes('jawopen')) inf[idx] = Math.max(0, Math.min(1, (expr.jawScaleY - 1.0) * 0.7));
        else if (lk.includes('eyewide')) inf[idx] = Math.max(0, Math.min(1, (expr.eyeScaleY - 1.0) * 1.4));
        else if (lk.includes('eyeblink')) inf[idx] = 1.0 - blinkMult;
        else if (lk.includes('browinnerup')) inf[idx] = Math.max(0, Math.min(1, expr.browY * 45));
      }
    }

    if (blend.lookAt && rig.head) {
      const tgt = resolveWorldPoint?.(blend.lookAt, shot, u) ?? resolveLookPoint(blend.lookAt, shot, u);
      const targetYaw = Math.atan2(tgt[0] - pos[0], tgt[2] - pos[2]);
      let relYaw = targetYaw - yaw;
      while (relYaw > Math.PI) relYaw -= Math.PI * 2;
      while (relYaw < -Math.PI) relYaw += Math.PI * 2;
      const clampedYaw = Math.max(-0.85, Math.min(0.85, relYaw));
      const horiz = Math.max(0.2, Math.hypot(tgt[0] - pos[0], tgt[2] - pos[2]));
      const dy = tgt[1] - (pos[1] + actor.heightMeters * 0.88);
      const clampedPitch = Math.max(-0.45, Math.min(0.45, -Math.atan2(dy, horiz)));

      if (rig.neck) {
        rig.neck.rotation.y += clampedYaw * 0.35;
        rig.neck.rotation.x += clampedPitch * 0.35;
      }
      rig.head.rotation.y += clampedYaw * 0.55;
      rig.head.rotation.x += clampedPitch * 0.55;
    }
  }

  dispose(): void {
    this.dracoLoader?.dispose();
    this.ktx2Loader?.dispose();
  }
}
