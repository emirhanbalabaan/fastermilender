import * as THREE from 'three';
import { RGBELoader } from 'three/examples/jsm/loaders/RGBELoader.js';
import {
  BloomEffect,
  Effect,
  EffectComposer,
  EffectPass,
  RenderPass,
  SMAAEffect,
  SMAAPreset,
  ToneMappingEffect,
  ToneMappingMode,
} from 'postprocessing';
import { N8AOPostPass } from 'n8ao';
import type { AtmosphereHandle } from './Atmosphere';

/**
 * Realistic outdoor look ported from the BuilderGo "balaban-shorts" pipeline:
 * HDRI sky + matching sun -> N8AO -> bloom -> AgX -> film grade -> SMAA.
 * Enabled per shot with an atmosphere preset that starts with "real_".
 */
interface Mood {
  hdri: string;
  skyIntensity: number;
  envIntensity: number;
  sunIntensity: number;
  sunColor: number;
  sunElevation: number;
  sunAzimuth: number;
  exposure: number;
  fogTint: number;
  fogDensity: number;
  contrast: number;
  saturation: number;
  warmth: number;
}

const MOODS: Record<string, Mood> = {
  real_day: {
    hdri: 'sky_day_cloudy', skyIntensity: 0.62, envIntensity: 0.72, sunIntensity: 5.6, sunColor: 0xffe9c8,
    sunElevation: 50, sunAzimuth: 222, exposure: 1.42, fogTint: 0xbdcbd8, fogDensity: 0.0022,
    contrast: 1.14, saturation: 1.1, warmth: 0.008,
  },
  real_gold: {
    hdri: 'sky_sunset', skyIntensity: 0.7, envIntensity: 0.75, sunIntensity: 6.6, sunColor: 0xffc58a,
    sunElevation: 17, sunAzimuth: 349, exposure: 1.2, fogTint: 0xd9bfa6, fogDensity: 0.0026,
    contrast: 1.16, saturation: 1.14, warmth: 0.012,
  },
};

const PIXEL_RATIO = 1.5;

const NOISE = `
float rlH(vec2 p){ p=fract(p*vec2(123.34,456.21)); p+=dot(p,p+45.32); return fract(p.x*p.y); }
float rlN(vec2 p){ vec2 i=floor(p),f=fract(p); f=f*f*(3.-2.*f); return mix(mix(rlH(i),rlH(i+vec2(1,0)),f.x),mix(rlH(i+vec2(0,1)),rlH(i+vec2(1,1)),f.x),f.y); }
float rlFbm(vec2 p){ float a=.5,s=0.; mat2 m=mat2(1.6,1.2,-1.2,1.6); for(int i=0;i<5;i++){ s+=a*rlN(p); p=m*p+7.3; a*=.5; } return s; }
`;

/** Guards against NaN/Inf pixels that would blacken the bloom chain. */
class SanitizeEffect extends Effect {
  constructor() {
    super('Sanitize', `
      bool okf(float x){ return (floatBitsToUint(x)&0x7f800000u)!=0x7f800000u; }
      void mainImage(const in vec4 i,const in vec2 uv,out vec4 o){
        bool k=okf(i.r)&&okf(i.g)&&okf(i.b); o=vec4(k?clamp(i.rgb,0.,60.):vec3(.2),1.);
      }`);
  }
}

class ExposureEffect extends Effect {
  constructor() {
    super('Exposure', 'uniform float uE; void mainImage(const in vec4 i,const in vec2 uv,out vec4 o){ o=vec4(i.rgb*uE,i.a); }', {
      uniforms: new Map([['uE', new THREE.Uniform(1)]]),
    });
  }
}

class FilmEffect extends Effect {
  constructor() {
    super('Film', `
      uniform float uC,uS,uWm,uSeed;
      float hh(vec2 p){ vec3 q=fract(vec3(p.xyx)*.1031); q+=dot(q,q.yzx+33.33); return fract((q.x+q.y)*q.z); }
      void mainImage(const in vec4 i,const in vec2 uv,out vec4 o){
        vec3 c=pow(max(i.rgb,0.),vec3(1./2.2)); float l=dot(c,vec3(.2126,.7152,.0722));
        c=mix(vec3(l),c,uS); c=(c-.45)*uC+.45;
        c+=vec3(uWm,uWm*.3,-uWm)*smoothstep(.3,1.,l)+vec3(-.008,.002,.012)*(1.-smoothstep(0.,.4,l));
        vec2 v=(uv-.5)*vec2(.8,1.); c*=1.-.24*smoothstep(.12,.62,dot(v,v)*1.6);
        float g=hh(uv*vec2(1080.,1920.)+uSeed)-.5; c+=g*.009*(1.-.6*l);
        o=vec4(pow(clamp(c,0.,1.),vec3(2.2)),i.a);
      }`, {
      uniforms: new Map([
        ['uC', new THREE.Uniform(1.1)],
        ['uS', new THREE.Uniform(1)],
        ['uWm', new THREE.Uniform(0)],
        ['uSeed', new THREE.Uniform(0)],
      ]),
    });
  }
}

/** Breaks up texture tiling with world-space dirt; `real_ground` also gets wet puddles. */
export function applyRealisticSurfaces(root: THREE.Object3D): void {
  const seen = new Set<THREE.Material>();
  root.traverse((child) => {
    if (!(child instanceof THREE.Mesh)) return;
    const m = child.material as THREE.MeshStandardMaterial;
    if (!m?.name?.startsWith('real_') || !(m instanceof THREE.MeshStandardMaterial) || seen.has(m)) return;
    seen.add(m);
    const ground = m.name === 'real_ground';
    for (const t of [m.map, m.normalMap, m.roughnessMap]) if (t) t.anisotropy = 8;
    m.onBeforeCompile = (s) => {
      s.vertexShader = 'varying vec3 vRl;\n' + s.vertexShader.replace(
        '#include <begin_vertex>',
        '#include <begin_vertex>\n vRl=(modelMatrix*vec4(position,1.)).xyz;'
      );
      let f = 'varying vec3 vRl; float rlWet=0.;\n' + NOISE + s.fragmentShader;
      f = ground
        ? f
            .replace('#include <map_fragment>', `#include <map_fragment>
              diffuseColor.rgb=mix(diffuseColor.rgb, diffuse*texture2D(map,vMapUv*.23+.4).rgb, .45);
              diffuseColor.rgb*=.55+.8*rlFbm(vRl.xz*.16);
              float rlLow=vRl.y+(rlFbm(vRl.xz*.8)-.5)*.10;
              float rlDamp=smoothstep(.035,-.05,rlLow); rlWet=smoothstep(-.035,-.075,rlLow);
              diffuseColor.rgb*=mix(1.,.55,rlDamp);
              diffuseColor.rgb=mix(diffuseColor.rgb,vec3(.055,.040,.026),rlWet*.92);`)
            .replace('#include <roughnessmap_fragment>', `#include <roughnessmap_fragment>
              roughnessFactor=mix(mix(roughnessFactor,.62,rlDamp),.08,rlWet);`)
            .replace('#include <normal_fragment_maps>', `vec3 rlFlat=normal;
              #include <normal_fragment_maps>
              normal=normalize(mix(normal,rlFlat,rlWet*.97));`)
        : f.replace('#include <map_fragment>', `#include <map_fragment>
              { vec2 q=vec2(vRl.x+vRl.z*.7,vRl.y); float a=rlFbm(q*.35), b=rlFbm(vec2(q.x*2.6,q.y*.22)), c=rlFbm(q*4.);
                diffuseColor.rgb*=mix(1.,.45+.75*a+.35*(b-.35)+.2*(c-.4),.6);
                diffuseColor.rgb*=mix(vec3(.55,.50,.45),vec3(1.),smoothstep(.2,2.6,vRl.y+a*1.5)); }`);
      s.fragmentShader = f;
    };
    m.customProgramCacheKey = () => (ground ? 'fm-real-ground' : 'fm-real-surface');
    m.needsUpdate = true;
  });
}

/**
 * Wool and seams for exported people (material `person_cloth`). Vertex alpha marks cloth (1) or skin (0).
 * Everything is computed in the rest pose, so folds and seams stay on the garment while it moves.
 */
export function applyClothSurfaces(root: THREE.Object3D): void {
  root.traverse((child) => {
    if (!(child instanceof THREE.Mesh)) return;
    const m = child.material as THREE.MeshStandardMaterial;
    if (!(m instanceof THREE.MeshStandardMaterial) || !m.name.startsWith('person_cloth')) return;
    m.onBeforeCompile = (s) => {
      s.vertexShader = 'varying vec3 vRl;\n' + s.vertexShader.replace('#include <begin_vertex>', '#include <begin_vertex>\n vRl=position;');
      s.fragmentShader = `varying vec3 vRl; float rlCloth=0.; float rlSeam=0.;
        ${NOISE}
        float rlBand(float x,float c,float w){ return 1.-smoothstep(w*.5,w,abs(x-c)); }
        float rlFold(vec3 p){
          float sleeve=smoothstep(.17,.24,abs(p.x))*step(1.25,p.y);
          float body=rlFbm(vec2(atan(p.x,p.z)*3.2,p.y*1.7))*.022+rlFbm(vec2(p.x*13.+p.z*9.,p.y*16.))*.005;
          float arm=rlFbm(vec2(abs(p.x)*17.,(p.y+p.z)*6.))*.016;
          return mix(body,arm,sleeve)+rlFbm(p.xy*150.+p.z*90.)*.0007;
        }
        ` + s.fragmentShader
        .replace('#include <color_fragment>', `#include <color_fragment>
          rlCloth=vColor.a;
          { float back=step(vRl.z,-.02), coat=step(.60,vRl.y);
            rlSeam=max(rlSeam,rlBand(vRl.x,0.,.006)*back*coat*step(vRl.y,1.46));
            rlSeam=max(rlSeam,max(rlBand(vRl.y,1.125,.005),rlBand(vRl.y,1.075,.005))*back*step(abs(vRl.x),.16));
            rlSeam=max(rlSeam,rlBand(abs(vRl.x),.655,.006)*step(1.3,vRl.y));
            rlSeam=max(rlSeam,rlBand(abs(vRl.x)+(vRl.y-1.42)*.75,.175,.005)*step(1.36,vRl.y)*step(abs(vRl.x),.2));
            float n=rlFbm(vRl.xy*13.+vRl.z*9.), w=rlFbm(vRl.xy*210.+vRl.z*130.);
            vec3 c=diffuseColor.rgb*(.62+.60*n+.30*(w-.45))*(1.-.55*rlSeam);
            c=mix(c,vec3(.16,.12,.085),smoothstep(.45,.04,vRl.y)*.55*n);
            diffuseColor.rgb=mix(diffuseColor.rgb,c,rlCloth); }`)
        .replace('#include <normal_fragment_maps>', `#include <normal_fragment_maps>
          { float h=(rlFold(vRl)-rlSeam*.004)*rlCloth; vec3 P=-vViewPosition, dx=dFdx(P), dy=dFdy(P);
            vec3 r1=cross(dy,normal), r2=cross(normal,dx); float det=dot(dx,r1);
            vec3 g=sign(det)*(dFdx(h)*r1+dFdy(h)*r2); normal=normalize(max(abs(det),1e-9)*normal-g*1.5); }`);
    };
    m.customProgramCacheKey = () => 'fm-person-cloth';
    m.needsUpdate = true;
  });
}

interface LoadedMood {
  mood: Mood;
  background: THREE.DataTexture;
  environment: THREE.WebGLRenderTarget;
  sunDir: THREE.Vector3;
  rotation: number;
  fog: THREE.Color;
}

export class RealisticLook {
  private moods = new Map<string, LoadedMood>();
  private composer?: EffectComposer;
  private exposure = new ExposureEffect();
  private film = new FilmEffect();
  private active: LoadedMood | null = null;
  private saved?: { environment: THREE.Texture | null; environmentIntensity: number; toneMapping: THREE.ToneMapping; near: number; far: number; shadowSize: number };
  private width = 540;
  private height = 960;

  constructor(
    private renderer: THREE.WebGLRenderer,
    private scene: THREE.Scene,
    private camera: THREE.PerspectiveCamera,
    private assetBaseUrl: string
  ) {}

  static handles(preset: string): boolean {
    return preset in MOODS;
  }

  get isActive(): boolean {
    return this.active !== null;
  }

  private async load(preset: string): Promise<LoadedMood> {
    const cached = this.moods.get(preset);
    if (cached) return cached;
    const mood = MOODS[preset];
    const hdr = await new RGBELoader().loadAsync(`${this.assetBaseUrl}/hdri/${mood.hdri}.hdr`);
    const { data, width: iw, height: ih } = hdr.image as unknown as { data: Uint16Array; width: number; height: number };
    const from = THREE.DataUtils.fromHalfFloat;
    const to = THREE.DataUtils.toHalfFloat;

    // The directional light is the sun, so clamp the sun disc in the sky; remember where it was.
    let brightest = 0;
    let sunU = 0;
    for (let i = 0; i < data.length; i += 4) {
      const l = Math.max(from(data[i]), from(data[i + 1]), from(data[i + 2]));
      const px = i / 4;
      if (l > brightest && px < (iw * ih) / 2) {
        brightest = l;
        sunU = (px % iw) / iw;
      }
      if (l > 8) for (let c = 0; c < 3; c++) data[i + c] = to((from(data[i + c]) * 8) / l);
    }
    const horizon = [0, 0, 0];
    let count = 0;
    for (let y = Math.floor(ih * 0.455); y < ih * 0.492; y++) {
      for (let x = 0; x < iw; x += 4) {
        const i = (y * iw + x) * 4;
        for (let c = 0; c < 3; c++) horizon[c] += from(data[i + c]);
        count++;
      }
    }
    hdr.mapping = THREE.EquirectangularReflectionMapping;
    hdr.generateMipmaps = true;
    hdr.minFilter = THREE.LinearMipmapLinearFilter;
    hdr.wrapS = THREE.RepeatWrapping;
    hdr.needsUpdate = true;

    const az = THREE.MathUtils.degToRad(mood.sunAzimuth);
    const el = THREE.MathUtils.degToRad(mood.sunElevation);
    const sunDir = new THREE.Vector3(Math.cos(az) * Math.cos(el), Math.sin(el), -Math.sin(az) * Math.cos(el));
    const rotation = (sunU - 0.5) * Math.PI * 2 - Math.atan2(sunDir.z, sunDir.x);
    const fog = new THREE.Color(horizon[0] / count, horizon[1] / count, horizon[2] / count).multiplyScalar(mood.skyIntensity * 0.85);
    const lum = fog.r * 0.3 + fog.g * 0.55 + fog.b * 0.15;
    fog.lerp(new THREE.Color(mood.fogTint).multiplyScalar(lum / 0.62), 0.75);

    const pmrem = new THREE.PMREMGenerator(this.renderer);
    const environment = pmrem.fromEquirectangular(hdr);
    pmrem.dispose();
    const loaded = { mood, background: hdr, environment, sunDir, rotation, fog };
    this.moods.set(preset, loaded);
    return loaded;
  }

  private buildComposer(): EffectComposer {
    const composer = new EffectComposer(this.renderer, { frameBufferType: THREE.HalfFloatType });
    composer.addPass(new RenderPass(this.scene, this.camera));
    const ao = new N8AOPostPass(this.scene, this.camera, this.width * PIXEL_RATIO, this.height * PIXEL_RATIO);
    Object.assign(ao.configuration, { aoRadius: 2.2, distanceFalloff: 1, intensity: 3.2, gammaCorrection: false, transparencyAware: false, aoSamples: 32, denoiseSamples: 8, denoiseRadius: 6 });
    composer.addPass(ao);
    composer.addPass(new EffectPass(this.camera, new SanitizeEffect()));
    composer.addPass(new EffectPass(
      this.camera,
      this.exposure,
      new BloomEffect({ luminanceThreshold: 1.0, luminanceSmoothing: 0.3, intensity: 0.45, mipmapBlur: true, radius: 0.8 }),
      new ToneMappingEffect({ mode: ToneMappingMode.AGX }),
      this.film
    ));
    composer.addPass(new EffectPass(this.camera, new SMAAEffect({ preset: SMAAPreset.ULTRA })));
    return composer;
  }

  /** Switches the shared scene to the realistic mood. Call after `atmosphere.apply`. */
  async apply(preset: string, atmosphere: AtmosphereHandle, localTime: number, fogScale: number): Promise<void> {
    const loaded = await this.load(preset);
    const { mood } = loaded;
    const key = atmosphere.keyLight;
    if (!this.active) {
      this.saved = {
        environment: this.scene.environment,
        environmentIntensity: this.scene.environmentIntensity,
        toneMapping: this.renderer.toneMapping,
        near: this.camera.near,
        far: this.camera.far,
        shadowSize: key.shadow.mapSize.x,
      };
      this.renderer.toneMapping = THREE.NoToneMapping;
      this.renderer.setPixelRatio(PIXEL_RATIO);
      this.composer ??= this.buildComposer();
      this.setShadowMapSize(key, 4096);
      this.camera.near = 0.15;
      this.camera.far = 2000;
      this.active = loaded;
      this.setSize(this.width, this.height);
    }
    this.active = loaded;

    this.scene.background = loaded.background;
    this.scene.environment = loaded.environment.texture;
    this.scene.backgroundRotation.set(0, loaded.rotation, 0);
    this.scene.environmentRotation.set(0, loaded.rotation, 0);
    this.scene.backgroundIntensity = mood.skyIntensity;
    this.scene.environmentIntensity = mood.envIntensity;
    if (this.scene.fog instanceof THREE.FogExp2) {
      this.scene.fog.color.copy(loaded.fog);
      this.scene.fog.density = mood.fogDensity * fogScale;
    }
    key.color.setHex(mood.sunColor);
    key.intensity = mood.sunIntensity;
    atmosphere.hemiLight.intensity = 0;
    atmosphere.rimLight.intensity = 0;
    atmosphere.beamsGroup.visible = false;

    this.exposure.uniforms.get('uE')!.value = mood.exposure;
    this.film.uniforms.get('uC')!.value = mood.contrast;
    this.film.uniforms.get('uS')!.value = mood.saturation;
    this.film.uniforms.get('uWm')!.value = mood.warmth;
    this.film.uniforms.get('uSeed')!.value = (localTime * 61.7) % 100;
  }

  /** Restores everything the stylised presets expect. */
  deactivate(atmosphere: AtmosphereHandle): void {
    if (!this.active || !this.saved) return;
    this.active = null;
    this.scene.environment = this.saved.environment;
    this.scene.environmentIntensity = this.saved.environmentIntensity;
    this.scene.environmentRotation.set(0, 0, 0);
    this.scene.backgroundRotation.set(0, 0, 0);
    this.scene.backgroundIntensity = 1;
    this.renderer.toneMapping = this.saved.toneMapping;
    this.renderer.setPixelRatio(1);
    this.camera.near = this.saved.near;
    this.camera.far = this.saved.far;
    this.setShadowMapSize(atmosphere.keyLight, this.saved.shadowSize);
  }

  private setShadowMapSize(light: THREE.DirectionalLight, size: number): void {
    light.shadow.mapSize.set(size, size);
    light.shadow.map?.dispose();
    light.shadow.map = null;
  }

  /** Fits the sun shadow around the visible part of the scene in front of the camera. */
  fitSun(light: THREE.DirectionalLight): void {
    if (!this.active) return;
    const half = 24;
    const fwd = this.camera.getWorldDirection(new THREE.Vector3());
    const center = this.camera.position.clone().addScaledVector(fwd, half * 0.75);
    // Snap to a grid so shadow edges do not crawl while the camera moves.
    center.set(Math.round(center.x / 2) * 2, 0, Math.round(center.z / 2) * 2);
    const cam = light.shadow.camera;
    Object.assign(cam, { left: -half, right: half, top: half, bottom: -half, near: 1, far: 260 });
    cam.updateProjectionMatrix();
    light.target.position.copy(center);
    light.position.copy(this.active.sunDir).multiplyScalar(120).add(center);
    light.target.updateMatrixWorld();
  }

  setSize(width: number, height: number): void {
    this.width = width;
    this.height = height;
    if (this.active) this.composer?.setSize(width, height);
  }

  render(): void {
    this.composer?.render();
  }

  dispose(): void {
    this.composer?.dispose();
    for (const m of this.moods.values()) {
      m.background.dispose();
      m.environment.dispose();
    }
    this.moods.clear();
  }
}
