import * as THREE from 'three';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { RoomEnvironment } from 'three/examples/jsm/environments/RoomEnvironment.js';
import {
  BlendFunction,
  BloomEffect,
  ChromaticAberrationEffect,
  DepthOfFieldEffect,
  EffectComposer,
  EffectPass,
  NoiseEffect,
  RenderPass,
  ToneMappingEffect,
  ToneMappingMode,
  VignetteEffect,
} from 'postprocessing';
import { N8AOPostPass } from 'n8ao';
import type { CameraControlMode, LookTarget, PostFxMode, Shot, Story } from '../types';
import { ActorController, type LoadedActor } from './ActorController';
import { buildProceduralFallbackEnv, createAtmosphere, type AtmosphereHandle } from './Atmosphere';
import { applyCameraRig } from './CameraRig';
import { applyMicroTexturesToObject, disposeMicroTextures } from './MicroTextures';
import { applyRealisticSurfaces, RealisticLook } from './RealisticLook';
import { blurModeForShot, FrameAccumulator, planBlur, screenMotionPx } from './MotionBlur';
import { drawShortsOverlay } from './ShortsOverlay';
import { drawWordCaptions, loadCaptionFont } from './WordCaptions';
import { evaluateEasing, evaluateStageAction, mapGlobalTimeToShot, sampleActorPosition } from './timeline';

interface EnvNodeRest {
  obj: THREE.Object3D;
  position: THREE.Vector3;
  rotation: THREE.Euler;
  materials: Array<{ mat: THREE.MeshStandardMaterial; baseEmissiveIntensity: number }>;
}

function disposeObject3D(obj: THREE.Object3D, renderer: THREE.WebGLRenderer): void {
  obj.traverse((child) => {
    if (child instanceof THREE.Mesh) {
      child.geometry.dispose();
      const mats = Array.isArray(child.material) ? child.material : [child.material];
      for (const m of mats) {
        if (m) {
          for (const key of Object.keys(m)) {
            const val = (m as unknown as Record<string, unknown>)[key];
            if (val instanceof THREE.Texture && !val.userData?.sharedCache) {
              val.dispose();
            }
          }
          m.dispose();
        }
      }
    }
  });
  renderer.renderLists.dispose();
}

export class SceneEngine {
  readonly renderer: THREE.WebGLRenderer;
  readonly scene: THREE.Scene;
  readonly camera: THREE.PerspectiveCamera;
  readonly compositeCanvas: HTMLCanvasElement;
  private compositeCtx: CanvasRenderingContext2D;

  private atmosphere: AtmosphereHandle;
  private actorController: ActorController;
  private envLoader = new GLTFLoader();
  private controls: OrbitControls;
  private raycaster = new THREE.Raycaster();
  private floorPlane = new THREE.Plane(new THREE.Vector3(0, 1, 0), 0);
  private draggingActorId: string | null = null;

  private envRT: THREE.WebGLRenderTarget;
  private composer?: EffectComposer;
  private real: RealisticLook;
  private accumulator = new FrameAccumulator();
  private caEffect?: ChromaticAberrationEffect;
  private dofEffect?: DepthOfFieldEffect;
  private postFxMode: PostFxMode = 'cinematic';
  private cameraMode: CameraControlMode = 'director';

  private loadedActors = new Map<string, LoadedActor>();
  private currentEnvKey: string | null = null;
  private currentEnvObj: THREE.Object3D | null = null;
  private envNodeRest = new Map<string, EnvNodeRest>();
  private castHeights: Record<string, number> = {};

  private currentStory: Story | null = null;
  private loadQueue: Promise<void> = Promise.resolve();
  private pendingRaf: number | null = null;
  private lastTime = 0;
  private showSafeZones = true;
  private assetBaseUrl: string;

  public onActorMoved?: (actorId: string, newPos: [number, number, number]) => void;

  constructor(displayCanvas: HTMLCanvasElement, assetBaseUrl = '/project') {
    this.assetBaseUrl = assetBaseUrl;
    this.compositeCanvas = displayCanvas;
    const ctx = displayCanvas.getContext('2d');
    if (!ctx) throw new Error('2D composite canvas context unavailable.');
    this.compositeCtx = ctx;

    const glCanvas = document.createElement('canvas');
    this.renderer = new THREE.WebGLRenderer({
      canvas: glCanvas,
      antialias: true,
      powerPreference: 'high-performance',
      preserveDrawingBuffer: true,
    });
    this.renderer.outputColorSpace = THREE.SRGBColorSpace;
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    this.renderer.setPixelRatio(1);

    this.scene = new THREE.Scene();
    // Lightweight ~1.5 MB IBL reflections for realistic metal/jacket/wet-floor sheen on 2 GB GPUs
    const pmrem = new THREE.PMREMGenerator(this.renderer);
    const roomEnv = new RoomEnvironment();
    this.envRT = pmrem.fromScene(roomEnv, 0.04);
    this.scene.environment = this.envRT.texture;
    this.scene.environmentIntensity = 0.48;
    roomEnv.dispose();
    pmrem.dispose();

    this.camera = new THREE.PerspectiveCamera(40, 9 / 16, 0.05, 100);
    this.atmosphere = createAtmosphere(this.scene);
    this.actorController = new ActorController(this.renderer);
    this.real = new RealisticLook(this.renderer, this.scene, this.camera, assetBaseUrl);

    // OrbitControls attached to visible canvas, active ONLY in free_orbit mode (0% idle GPU!)
    this.controls = new OrbitControls(this.camera, displayCanvas);
    this.controls.enableDamping = false;
    this.controls.enabled = false;
    this.controls.target.set(0, 1.1, 0.5);
    this.controls.addEventListener('change', () => {
      if (this.cameraMode === 'free_orbit') this.invalidate();
    });

    this.bindPointerDragHandlers(displayCanvas);
    this.setRenderSize(540, 960);
    this.rebuildPostFx();
  }

  private getPointerNdc(canvas: HTMLCanvasElement, ev: PointerEvent): THREE.Vector2 {
    const rect = canvas.getBoundingClientRect();
    return new THREE.Vector2(
      ((ev.clientX - rect.left) / Math.max(1, rect.width)) * 2 - 1,
      -((ev.clientY - rect.top) / Math.max(1, rect.height)) * 2 + 1
    );
  }

  private bindPointerDragHandlers(canvas: HTMLCanvasElement): void {
    canvas.addEventListener('pointerdown', (ev) => {
      if (this.cameraMode !== 'free_orbit' || ev.button !== 0) return;
      const ndc = this.getPointerNdc(canvas, ev);
      this.raycaster.setFromCamera(ndc, this.camera);
      const actorRoots = Array.from(this.loadedActors.values())
        .filter((a) => a.root.visible)
        .map((a) => a.root);
      const hits = this.raycaster.intersectObjects(actorRoots, true);
      if (hits.length > 0) {
        const actorId = hits[0].object.userData.actorId as string | undefined;
        if (actorId) {
          this.draggingActorId = actorId;
          this.controls.enabled = false;
          canvas.setPointerCapture(ev.pointerId);
        }
      }
    });

    canvas.addEventListener('pointermove', (ev) => {
      if (!this.draggingActorId) return;
      const actor = this.loadedActors.get(this.draggingActorId);
      if (!actor) return;
      const ndc = this.getPointerNdc(canvas, ev);
      this.raycaster.setFromCamera(ndc, this.camera);
      const hit = new THREE.Vector3();
      if (this.raycaster.ray.intersectPlane(this.floorPlane, hit)) {
        actor.root.position.set(
          Math.max(-3.5, Math.min(3.5, hit.x)),
          0,
          Math.max(-5.0, Math.min(5.0, hit.z))
        );
        this.invalidate();
      }
    });

    const release = () => {
      if (!this.draggingActorId) return;
      const id = this.draggingActorId;
      const actor = this.loadedActors.get(id);
      this.draggingActorId = null;
      if (this.cameraMode === 'free_orbit') this.controls.enabled = true;
      if (actor && this.onActorMoved) {
        const p = actor.root.position;
        this.onActorMoved(id, [
          Math.round(p.x * 100) / 100,
          0,
          Math.round(p.z * 100) / 100,
        ]);
      }
    };
    canvas.addEventListener('pointerup', release);
    canvas.addEventListener('pointercancel', release);
  }

  setCameraMode(mode: CameraControlMode): void {
    this.cameraMode = mode;
    this.controls.enabled = mode === 'free_orbit';
    if (mode === 'free_orbit') {
      this.controls.update();
    }
    this.invalidate();
  }

  setRenderSize(width: number, height: number): void {
    const w = Math.max(180, Math.round(width));
    const h = Math.max(320, Math.round(height));
    if (this.compositeCanvas.width !== w || this.compositeCanvas.height !== h) {
      this.compositeCanvas.width = w;
      this.compositeCanvas.height = h;
    }
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.composer?.setSize(w, h);
    this.real.setSize(w, h);
  }

  setShowSafeZones(enabled: boolean): void {
    this.showSafeZones = enabled;
    this.invalidate();
  }

  setPostFxMode(mode: PostFxMode): void {
    if (this.postFxMode === mode) return;
    this.postFxMode = mode;
    this.rebuildPostFx();
    this.invalidate();
  }

  private rebuildPostFx(): void {
    this.composer?.dispose();
    this.composer = undefined;
    this.caEffect = undefined;
    this.dofEffect = undefined;

    if (this.postFxMode === 'raw_ultra_low') {
      this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
      this.renderer.toneMappingExposure = 1.08;
      return;
    }

    // Critical: disable renderer toneMapping so pmndrs ToneMappingEffect does NOT double-apply!
    this.renderer.toneMapping = THREE.NoToneMapping;

    const composer = new EffectComposer(this.renderer);
    if (this.postFxMode === 'n8ao') {
      const n8ao = new N8AOPostPass(
        this.scene,
        this.camera,
        this.compositeCanvas.width,
        this.compositeCanvas.height
      );
      n8ao.configuration.halfRes = true;
      n8ao.configuration.aoRadius = 0.65;
      n8ao.configuration.intensity = 1.9;
      n8ao.configuration.aoSamples = 8;
      n8ao.configuration.denoiseSamples = 4;
      composer.addPass(n8ao);
    } else {
      composer.addPass(new RenderPass(this.scene, this.camera));
    }

    const dofEffect = new DepthOfFieldEffect(this.camera, {
      worldFocusDistance: 2.4,
      worldFocusRange: 2.0,
      bokehScale: 0,
      resolutionScale: 0.45,
    });
    dofEffect.target = new THREE.Vector3(0, 1.4, 0);
    dofEffect.blendMode.opacity.value = 0;
    this.dofEffect = dofEffect;

    const bloom = new BloomEffect({
      intensity: 0.35,
      luminanceThreshold: 0.82,
      mipmapBlur: true,
    });
    const noise = new NoiseEffect({
      blendFunction: BlendFunction.OVERLAY,
      premultiply: true,
    });
    noise.blendMode.opacity.value = 0.055;
    const caEffect = new ChromaticAberrationEffect({
      offset: new THREE.Vector2(0.0004, 0.0002),
      radialModulation: true,
      modulationOffset: 0.22,
    });
    this.caEffect = caEffect;
    const vignette = new VignetteEffect({ darkness: 0.42, offset: 0.25 });
    const toneMapping = new ToneMappingEffect({ mode: ToneMappingMode.ACES_FILMIC });
    composer.addPass(new EffectPass(this.camera, dofEffect, bloom, noise, caEffect, vignette, toneMapping));

    this.composer = composer;
  }

  /** Queued: overlapping loads would each add their own copy of a new actor to the scene. */
  loadStory(story: Story): Promise<void> {
    this.loadQueue = this.loadQueue.catch(() => undefined).then(() => this.loadStoryNow(story));
    return this.loadQueue;
  }

  private async loadStoryNow(story: Story): Promise<void> {
    this.currentStory = story;
    await this.actorController.loadExternalAnimations(story.animations, this.assetBaseUrl);

    for (const [id, actor] of this.loadedActors.entries()) {
      if (!story.cast[id]) {
        this.scene.remove(actor.root);
        disposeObject3D(actor.root, this.renderer);
        this.loadedActors.delete(id);
      }
    }

    this.castHeights = {};
    for (const [id, member] of Object.entries(story.cast)) {
      this.castHeights[id] = member.height_meters || 1.75;
      if (!this.loadedActors.has(id)) {
        const url = `${this.assetBaseUrl}/${member.model.replace(/^\/+/, '')}`;
        const actor = await this.actorController.loadActor(id, member, url);
        this.loadedActors.set(id, actor);
        this.scene.add(actor.root);
      }
    }

    for (const shot of story.shots) {
      for (const [id, action] of Object.entries(shot.actors)) {
        const actor = this.loadedActors.get(id);
        if (!actor || !action.prop?.endsWith('.glb')) continue;
        await this.actorController.loadHandProp(actor, action.prop, `${this.assetBaseUrl}/${action.prop.replace(/^\/+/, '')}`);
      }
    }
    if (story.voice?.words?.length) await loadCaptionFont();

    await this.renderAtTime(this.lastTime, this.showSafeZones);
  }

  private async ensureShotEnvironment(envFile: string | null | undefined): Promise<void> {
    const key = envFile ?? '__procedural_fallback__';
    if (this.currentEnvKey === key && this.currentEnvObj) return;

    if (this.currentEnvObj) {
      this.scene.remove(this.currentEnvObj);
      disposeObject3D(this.currentEnvObj, this.renderer);
      this.currentEnvObj = null;
      this.envNodeRest.clear();
    }

    let envObj: THREE.Object3D;
    if (envFile) {
      const url = `${this.assetBaseUrl}/${envFile.replace(/^\/+/, '')}`;
      const gltf = await this.envLoader.loadAsync(url);
      envObj = gltf.scene;
      envObj.traverse((child) => {
        if (child instanceof THREE.Mesh) {
          child.receiveShadow = true;
          // The realistic sun covers the whole street, so its sets cast real shadows
          child.castShadow = (child.material as THREE.Material).name?.startsWith('real_') ?? false;
        }
      });
    } else {
      envObj = buildProceduralFallbackEnv();
    }

    applyMicroTexturesToObject(envObj);
    applyRealisticSurfaces(envObj);
    envObj.traverse((child) => {
      if (!child.name || this.envNodeRest.has(child.name)) return;
      const seenMats = new Set<THREE.MeshStandardMaterial>();
      const materials: Array<{ mat: THREE.MeshStandardMaterial; baseEmissiveIntensity: number }> = [];
      child.traverse((sub) => {
        if (!(sub instanceof THREE.Mesh)) return;
        const mats = Array.isArray(sub.material) ? sub.material : [sub.material];
        for (const m of mats) {
          if (m instanceof THREE.MeshStandardMaterial && !seenMats.has(m)) {
            seenMats.add(m);
            materials.push({ mat: m, baseEmissiveIntensity: m.emissiveIntensity });
          }
        }
      });
      this.envNodeRest.set(child.name, {
        obj: child,
        position: child.position.clone(),
        rotation: child.rotation.clone(),
        materials,
      });
    });

    this.currentEnvObj = envObj;
    this.currentEnvKey = key;
    this.scene.add(envObj);
  }

  private fitShadowFrustum(activeActors: THREE.Object3D[]): void {
    const box = new THREE.Box3();
    for (const a of activeActors) {
      box.expandByObject(a);
    }
    const center = new THREE.Vector3(0, 1, 0);
    if (!box.isEmpty()) {
      box.getCenter(center);
    }
    const pad = 2.4;
    const cam = this.atmosphere.keyLight.shadow.camera;
    cam.left = -pad;
    cam.right = pad;
    cam.top = pad;
    cam.bottom = -pad;
    cam.near = 0.5;
    cam.far = 14.0;
    cam.updateProjectionMatrix();

    this.atmosphere.keyLight.position.set(center.x + 2.2, center.y + 3.8, center.z - 2.0);
    this.atmosphere.keyLight.target.position.copy(center);
    this.atmosphere.keyLight.target.updateMatrixWorld();
  }

  invalidate(): void {
    if (this.pendingRaf !== null) return;
    this.pendingRaf = requestAnimationFrame(() => {
      this.pendingRaf = null;
      void this.renderAtTime(this.lastTime, this.showSafeZones);
    });
  }

  setTime(globalTime: number): void {
    this.lastTime = globalTime;
    this.invalidate();
  }

  private resolveWorldTarget(
    target: LookTarget,
    shot: Story['shots'][number],
    u: number
  ): [number, number, number] {
    if (typeof target === 'string') {
      const envNode = this.envNodeRest.get(target);
      if (envNode) {
        envNode.obj.updateWorldMatrix(true, false);
        const wp = new THREE.Vector3();
        envNode.obj.getWorldPosition(wp);
        return [wp.x, wp.y, wp.z];
      }
      const act = shot.actors[target];
      if (act) {
        const base = sampleActorPosition(act, u);
        const h = this.castHeights[target] ?? 1.75;
        return [base[0], base[1] + h * 0.85, base[2]];
      }
      return [0, 1.4, 0];
    }
    return [target[0], target[1], target[2]];
  }

  async renderAtTime(
    globalTime: number,
    showSafeZones = this.showSafeZones,
    forceDirectorCamera = false
  ): Promise<void> {
    if (!this.currentStory || this.currentStory.shots.length === 0) return;
    this.lastTime = globalTime;
    const { shot, localTime } = await this.renderScene(this.currentStory, globalTime, forceDirectorCamera);
    const { width: w, height: h } = this.compositeCanvas;
    this.compositeCtx.clearRect(0, 0, w, h);
    this.compositeCtx.drawImage(this.renderer.domElement, 0, 0, w, h);
    this.drawOverlay(this.currentStory, shot, localTime, globalTime, showSafeZones);
  }

  /**
   * Renders one export frame with motion blur where the picture moves fast.
   * Text is drawn after the average so captions stay sharp. Returns the number of sub-frames.
   */
  async renderVideoFrame(globalTime: number): Promise<number> {
    const story = this.currentStory;
    if (!story || story.shots.length === 0) return 0;
    const fps = Math.max(1, story.fps);
    const { width: w, height: h } = this.compositeCanvas;
    // Half a millisecond forward: frame times such as 90/30 must not land before their cut by rounding
    const { shot, shotIndex, shotStart, localTime } = mapGlobalTimeToShot(story, globalTime + 5e-4);
    const px = screenMotionPx(shot, shotIndex, this.castHeights, localTime, fps, w, h);
    const plan = planBlur(px, blurModeForShot(story, shot));
    if (plan.samples <= 1) {
      await this.renderAtTime(globalTime, false, true);
      return 1;
    }
    this.lastTime = globalTime;
    // The shutter never crosses a cut
    const lo = Math.max(shotStart + 1e-4, globalTime - plan.shutter / fps / 2);
    const hi = Math.min(shotStart + shot.duration - 1e-4, globalTime + plan.shutter / fps / 2);
    this.accumulator.begin(w, h);
    for (let i = 0; i < plan.samples; i++) {
      await this.renderScene(story, lo + ((hi - lo) * i) / (plan.samples - 1), true, globalTime);
      this.accumulator.add(this.renderer.domElement);
    }
    this.accumulator.drawTo(this.compositeCtx);
    this.drawOverlay(story, shot, localTime, globalTime, false);
    return plan.samples;
  }

  private drawOverlay(story: Story, shot: Shot, localTime: number, globalTime: number, showSafeZones: boolean): void {
    const { width: w, height: h } = this.compositeCanvas;
    drawShortsOverlay(this.compositeCtx, w, h, shot.caption, localTime, showSafeZones, shot.transition);
    drawWordCaptions(this.compositeCtx, w, h, story.voice, globalTime);
  }

  /** Draws the 3D picture into the WebGL canvas. `grainTime` keeps film grain equal across sub-frames. */
  private async renderScene(
    story: Story,
    globalTime: number,
    forceDirectorCamera: boolean,
    grainTime = globalTime
  ): Promise<{ shot: Shot; localTime: number }> {
    const { shot, shotIndex, localTime, u } = mapGlobalTimeToShot(story, globalTime);

    await this.ensureShotEnvironment(shot.environment);
    const useReal = RealisticLook.handles(shot.atmosphere.preset);
    if (!useReal && this.real.isActive) {
      this.real.deactivate(this.atmosphere);
      this.scene.fog = null;
      this.setRenderSize(this.compositeCanvas.width, this.compositeCanvas.height);
    }
    this.atmosphere.apply(this.scene, shot.atmosphere, localTime);
    if (useReal) {
      await this.real.apply(shot.atmosphere.preset, this.atmosphere, grainTime, 1);
    }

    // Reset living stage objects to rest pose before deterministic per-frame evaluation
    for (const rest of this.envNodeRest.values()) {
      rest.obj.position.copy(rest.position);
      rest.obj.rotation.copy(rest.rotation);
      for (const entry of rest.materials) {
        entry.mat.emissiveIntensity = entry.baseEmissiveIntensity;
      }
    }
    for (const sa of shot.stage_actions ?? []) {
      const rest = this.envNodeRest.get(sa.node);
      if (!rest) continue;
      const ev = evaluateStageAction(sa, localTime, shot.duration);
      if (!ev.active) continue;
      if (ev.rotRad) {
        rest.obj.rotation.set(
          rest.rotation.x + ev.rotRad[0],
          rest.rotation.y + ev.rotRad[1],
          rest.rotation.z + ev.rotRad[2]
        );
      }
      if (ev.transOffset) {
        rest.obj.position.set(
          rest.position.x + ev.transOffset[0],
          rest.position.y + ev.transOffset[1],
          rest.position.z + ev.transOffset[2]
        );
      }
      if (ev.emissiveMult !== null) {
        for (const entry of rest.materials) {
          entry.mat.emissiveIntensity = entry.baseEmissiveIntensity * ev.emissiveMult;
        }
      }
    }

    const activeActorRoots: THREE.Object3D[] = [];
    for (const [id, loaded] of this.loadedActors.entries()) {
      const action = shot.actors[id];
      if (!action) {
        loaded.root.visible = false;
        continue;
      }
      loaded.root.visible = true;
      if (this.draggingActorId !== id) {
        this.actorController.updateActor(
          loaded,
          action,
          shot,
          localTime,
          u,
          (tgt, s, uVal) => this.resolveWorldTarget(tgt, s, uVal)
        );
      }
      activeActorRoots.push(loaded.root);
    }

    this.fitShadowFrustum(activeActorRoots);
    if (this.cameraMode === 'director' || forceDirectorCamera) {
      applyCameraRig(this.camera, shot.camera, shot, this.castHeights, shotIndex, localTime, u);
    } else {
      this.controls.update();
    }
    if (useReal) this.real.fitSun(this.atmosphere.keyLight);

    if (this.caEffect) {
      if (shot.transition === 'glitch_cut' && localTime < 0.22) {
        const pulse = (1 - localTime / 0.22) * 0.008;
        this.caEffect.offset.set(pulse, pulse * 0.45);
      } else {
        const s = Math.max(0, shot.camera.shake ?? 0);
        const amt = 0.0004 + (s > 0.25 ? (s - 0.25) * 0.0028 : 0);
        this.caEffect.offset.set(amt, amt * 0.5);
      }
    }

    if (this.dofEffect) {
      const bokeh = shot.camera.bokeh ?? 0;
      if (bokeh > 0.01) {
        const startTgt: LookTarget = shot.camera.focus_target ?? shot.camera.target;
        const p0 = this.resolveWorldTarget(startTgt, shot, u);
        let fx = p0[0];
        let fy = p0[1];
        let fz = p0[2];
        if (shot.camera.focus_target_end) {
          const p1 = this.resolveWorldTarget(shot.camera.focus_target_end, shot, u);
          const k = evaluateEasing(u, 'ease_in_out', localTime);
          fx = p0[0] + (p1[0] - p0[0]) * k;
          fy = p0[1] + (p1[1] - p0[1]) * k;
          fz = p0[2] + (p1[2] - p0[2]) * k;
        }
        this.dofEffect.target.set(fx, fy, fz);
        this.dofEffect.bokehScale = Math.min(5, bokeh);
        this.dofEffect.blendMode.opacity.value = 1.0;
      } else {
        this.dofEffect.bokehScale = 0;
        this.dofEffect.blendMode.opacity.value = 0.0;
      }
    }

    if (useReal) {
      this.real.render();
    } else if (this.composer && this.postFxMode !== 'raw_ultra_low') {
      this.composer.render();
    } else {
      this.renderer.render(this.scene, this.camera);
    }

    return { shot, localTime };
  }

  getEstimatedTextureMemoryInfo(): { textures: number; geometries: number; calls: number } {
    return {
      textures: this.renderer.info.memory.textures,
      geometries: this.renderer.info.memory.geometries,
      calls: this.renderer.info.render.calls,
    };
  }

  dispose(): void {
    if (this.pendingRaf !== null) cancelAnimationFrame(this.pendingRaf);
    this.controls.dispose();
    if (this.currentEnvObj) disposeObject3D(this.currentEnvObj, this.renderer);
    for (const a of this.loadedActors.values()) disposeObject3D(a.root, this.renderer);
    this.envNodeRest.clear();
    this.atmosphere.dispose();
    this.actorController.dispose();
    this.composer?.dispose();
    this.real.dispose();
    this.envRT.dispose();
    disposeMicroTextures();
    this.renderer.dispose();
  }
}
