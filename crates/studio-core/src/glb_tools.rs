use glam::{Mat4, Quat, Vec3};
use image::imageops::FilterType;
use image::{ImageFormat, ImageReader};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::Cursor;
use std::path::Path;
use thiserror::Error;

const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const GLB_VERSION: u32 = 2;
const CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
const CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"

#[derive(Debug, Error)]
pub enum GlbError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("glTF parse error: {0}")]
    Gltf(#[from] gltf::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("Invalid GLB container: {0}")]
    InvalidGlb(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextureInfo {
    pub index: usize,
    pub name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub mime_type: String,
    pub estimated_vram_mb: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlbReport {
    pub path: String,
    pub file_size_kb: f32,
    pub mesh_count: usize,
    pub triangle_count: u64,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub dimensions_meters: [f32; 3],
    pub ground_y_offset: f32,
    pub bone_count: usize,
    pub humanoid_rig_detected: bool,
    pub detected_bones: Vec<String>,
    pub node_names: Vec<String>,
    pub animations: Vec<String>,
    pub textures: Vec<TextureInfo>,
    pub estimated_vram_mb: f32,
    pub recommended_max_texture_dim: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizeReport {
    pub input: String,
    pub output: String,
    pub max_dim: u32,
    pub textures_resized: usize,
    pub before_file_kb: f32,
    pub after_file_kb: f32,
    pub before_vram_mb: f32,
    pub after_vram_mb: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizeGlbReport {
    pub input: String,
    pub output: String,
    pub scale_applied: f32,
    pub translation_applied: [f32; 3],
    pub before_dimensions_meters: [f32; 3],
    pub after_dimensions_meters: [f32; 3],
    pub after_ground_y_offset: f32,
    pub textures_resized: usize,
    pub after_vram_mb: f32,
}

fn estimate_rgba_mipmap_mb(width: u32, height: u32) -> f32 {
    // RGBA8 uncompressed + mipmap chain (~1.33x)
    (width as f64 * height as f64 * 4.0 * 1.3333 / (1024.0 * 1024.0)) as f32
}

fn is_humanoid_bone_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const KEYS: &[&str] = &[
        "hips",
        "pelvis",
        "spine",
        "chest",
        "neck",
        "head",
        "leftarm",
        "rightarm",
        "leftupperarm",
        "rightupperarm",
        "leftforearm",
        "rightforearm",
        "lefthand",
        "righthand",
        "leftleg",
        "rightleg",
        "leftupleg",
        "rightupleg",
    ];
    KEYS.iter().any(|k| lower.contains(k))
}

fn walk_node_bounds(
    node: gltf::Node,
    parent: Mat4,
    buffers: &[gltf::buffer::Data],
    min_out: &mut Vec3,
    max_out: &mut Vec3,
    found_any: &mut bool,
    tri_count: &mut u64,
    detected_bones: &mut Vec<String>,
) {
    if let Some(name) = node.name() {
        if is_humanoid_bone_name(name) && !detected_bones.iter().any(|b| b == name) {
            detected_bones.push(name.to_string());
        }
    }

    let local = match node.transform() {
        gltf::scene::Transform::Matrix { matrix } => Mat4::from_cols_array_2d(&matrix),
        gltf::scene::Transform::Decomposed {
            translation,
            rotation,
            scale,
        } => Mat4::from_scale_rotation_translation(
            Vec3::from_array(scale),
            Quat::from_xyzw(rotation[0], rotation[1], rotation[2], rotation[3]),
            Vec3::from_array(translation),
        ),
    };
    let world = parent * local;

    if let Some(mesh) = node.mesh() {
        for prim in mesh.primitives() {
            let reader = prim.reader(|buffer| Some(&buffers[buffer.index()]));
            if let Some(indices) = reader.read_indices() {
                *tri_count += (indices.into_u32().count() / 3) as u64;
            } else if let Some(pos) = reader.read_positions() {
                *tri_count += (pos.count() / 3) as u64;
            }
            if let Some(positions) = reader.read_positions() {
                for p in positions {
                    let wp = world.transform_point3(Vec3::from_array(p));
                    if !*found_any {
                        *min_out = wp;
                        *max_out = wp;
                        *found_any = true;
                    } else {
                        *min_out = min_out.min(wp);
                        *max_out = max_out.max(wp);
                    }
                }
            }
        }
    }

    for child in node.children() {
        walk_node_bounds(
            child,
            world,
            buffers,
            min_out,
            max_out,
            found_any,
            tri_count,
            detected_bones,
        );
    }
}

pub fn inspect_glb(path: &Path) -> Result<GlbReport, GlbError> {
    let meta = fs::metadata(path)?;
    let (doc, buffers, images) = gltf::import(path)?;

    let mut min_v = Vec3::ZERO;
    let mut max_v = Vec3::ZERO;
    let mut found_any = false;
    let mut tri_count = 0u64;
    let mut detected_bones = Vec::new();

    for scene in doc.scenes() {
        for node in scene.nodes() {
            walk_node_bounds(
                node,
                Mat4::IDENTITY,
                &buffers,
                &mut min_v,
                &mut max_v,
                &mut found_any,
                &mut tri_count,
                &mut detected_bones,
            );
        }
    }

    let bone_count: usize = doc.skins().map(|s| s.joints().count()).sum();
    let humanoid_rig_detected = detected_bones.len() >= 3
        || (detected_bones
            .iter()
            .any(|b| b.to_ascii_lowercase().contains("head"))
            && detected_bones
                .iter()
                .any(|b| b.to_ascii_lowercase().contains("hip") || b.to_ascii_lowercase().contains("leg")));

    let animations: Vec<String> = doc
        .animations()
        .enumerate()
        .map(|(i, a)| a.name().map(str::to_string).unwrap_or_else(|| format!("clip_{i}")))
        .collect();

    let mut node_names: Vec<String> = Vec::new();
    for node in doc.nodes() {
        if let Some(name) = node.name() {
            if !node_names.iter().any(|n| n == name) {
                node_names.push(name.to_string());
            }
        }
    }

    let mut textures = Vec::new();
    let mut tex_vram_mb = 0.0f32;
    let mut max_dim_found = 0u32;
    for (idx, img_data) in images.iter().enumerate() {
        let w = img_data.width;
        let h = img_data.height;
        max_dim_found = max_dim_found.max(w).max(h);
        let mb = estimate_rgba_mipmap_mb(w, h);
        tex_vram_mb += mb;
        let name = doc
            .images()
            .nth(idx)
            .and_then(|im| im.name().map(str::to_string));
        textures.push(TextureInfo {
            index: idx,
            name,
            width: w,
            height: h,
            mime_type: format!("{:?}", img_data.format),
            estimated_vram_mb: (mb * 100.0).round() / 100.0,
        });
    }

    // Geometry vertex/index GPU buffer estimate (~64 bytes per tri average conservative)
    let geom_mb = (tri_count as f64 * 64.0 / (1024.0 * 1024.0)) as f32;
    let total_vram = ((tex_vram_mb + geom_mb + 2.5) * 100.0).round() / 100.0;
    let dims = if found_any { max_v - min_v } else { Vec3::ZERO };

    Ok(GlbReport {
        path: path.display().to_string(),
        file_size_kb: ((meta.len() as f64 / 1024.0) * 10.0).round() as f32 / 10.0,
        mesh_count: doc.meshes().count(),
        triangle_count: tri_count,
        bounds_min: min_v.to_array(),
        bounds_max: max_v.to_array(),
        dimensions_meters: dims.to_array(),
        ground_y_offset: if found_any { -min_v.y } else { 0.0 },
        bone_count,
        humanoid_rig_detected,
        detected_bones,
        node_names,
        animations,
        textures,
        estimated_vram_mb: total_vram,
        recommended_max_texture_dim: if max_dim_found > 1024 { 1024 } else { max_dim_found.max(512) },
    })
}

fn read_glb_chunks(bytes: &[u8]) -> Result<(Value, Vec<u8>), GlbError> {
    if bytes.len() < 20 {
        return Err(GlbError::InvalidGlb("File too small".into()));
    }
    let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if magic != GLB_MAGIC || version != GLB_VERSION {
        return Err(GlbError::InvalidGlb("Not a valid GLB v2 file".into()));
    }

    let mut offset = 12usize;
    let mut json_val: Option<Value> = None;
    let mut bin_data: Vec<u8> = Vec::new();

    while offset + 8 <= bytes.len() {
        let chunk_len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let chunk_type = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
        offset += 8;
        if offset + chunk_len > bytes.len() {
            return Err(GlbError::InvalidGlb("Truncated GLB chunk".into()));
        }
        let slice = &bytes[offset..offset + chunk_len];
        match chunk_type {
            CHUNK_JSON => {
                json_val = Some(serde_json::from_slice(slice)?);
            }
            CHUNK_BIN => {
                bin_data = slice.to_vec();
            }
            _ => {}
        }
        offset += chunk_len;
    }

    let json = json_val.ok_or_else(|| GlbError::InvalidGlb("Missing JSON chunk".into()))?;
    Ok((json, bin_data))
}

fn write_glb_chunks(path: &Path, json: &Value, bin: &[u8]) -> Result<(), GlbError> {
    let mut json_bytes = serde_json::to_vec(json)?;
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let mut bin_bytes = bin.to_vec();
    while bin_bytes.len() % 4 != 0 {
        bin_bytes.push(0);
    }

    let total_len = 12 + 8 + json_bytes.len() + if bin_bytes.is_empty() { 0 } else { 8 + bin_bytes.len() };
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&GLB_VERSION.to_le_bytes());
    out.extend_from_slice(&(total_len as u32).to_le_bytes());

    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json_bytes);

    if !bin_bytes.is_empty() {
        out.extend_from_slice(&(bin_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&bin_bytes);
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, out)?;
    Ok(())
}

/// Downscales embedded PNG/JPEG textures inside a binary `.glb` exceeding `max_dim`,
/// repacking all bufferViews cleanly so the result stays a valid GLB v2 file.
pub fn optimize_glb_textures(
    input_path: &Path,
    output_path: &Path,
    max_dim: u32,
) -> Result<OptimizeReport, GlbError> {
    let before_report = inspect_glb(input_path)?;
    let raw = fs::read(input_path)?;
    let (mut json, old_bin) = read_glb_chunks(&raw)?;

    let mut image_bv_indices = std::collections::HashMap::<usize, String>::new();
    if let Some(images) = json.get("images").and_then(Value::as_array) {
        for img in images {
            if let Some(bv) = img.get("bufferView").and_then(Value::as_u64) {
                let mime = img
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("image/png")
                    .to_string();
                image_bv_indices.insert(bv as usize, mime);
            }
        }
    }

    let mut new_bin = Vec::<u8>::new();
    let mut textures_resized = 0usize;

    if let Some(buffer_views) = json.get_mut("bufferViews").and_then(Value::as_array_mut) {
        for (bv_idx, bv) in buffer_views.iter_mut().enumerate() {
            let byte_offset = bv.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let byte_length = bv.get("byteLength").and_then(Value::as_u64).unwrap_or(0) as usize;
            if byte_offset + byte_length > old_bin.len() {
                return Err(GlbError::InvalidGlb(format!(
                    "bufferView {bv_idx} exceeds binary chunk"
                )));
            }
            let slice = &old_bin[byte_offset..byte_offset + byte_length];
            let mut replacement: Option<Vec<u8>> = None;

            if let Some(mime) = image_bv_indices.get(&bv_idx) {
                if mime == "image/png" || mime == "image/jpeg" {
                    let reader = ImageReader::new(Cursor::new(slice)).with_guessed_format()?;
                    let img = reader.decode()?;
                    let (w, h) = (img.width(), img.height());
                    if w > max_dim || h > max_dim {
                        let resized = img.resize(max_dim, max_dim, FilterType::Lanczos3);
                        let mut encoded = Vec::new();
                        let fmt = if mime == "image/jpeg" {
                            ImageFormat::Jpeg
                        } else {
                            ImageFormat::Png
                        };
                        resized.write_to(&mut Cursor::new(&mut encoded), fmt)?;
                        replacement = Some(encoded);
                        textures_resized += 1;
                    }
                }
            }

            while new_bin.len() % 4 != 0 {
                new_bin.push(0);
            }
            let new_offset = new_bin.len();
            let data = replacement.as_deref().unwrap_or(slice);
            new_bin.extend_from_slice(data);

            bv["byteOffset"] = json!(new_offset);
            bv["byteLength"] = json!(data.len());
        }
    }

    if let Some(buffers) = json.get_mut("buffers").and_then(Value::as_array_mut) {
        if let Some(first) = buffers.first_mut() {
            first["byteLength"] = json!(new_bin.len());
        }
    }

    write_glb_chunks(output_path, &json, &new_bin)?;
    let after_report = inspect_glb(output_path)?;

    Ok(OptimizeReport {
        input: input_path.display().to_string(),
        output: output_path.display().to_string(),
        max_dim,
        textures_resized,
        before_file_kb: before_report.file_size_kb,
        after_file_kb: after_report.file_size_kb,
        before_vram_mb: before_report.estimated_vram_mb,
        after_vram_mb: after_report.estimated_vram_mb,
    })
}

/// Normalizes an external `.glb` (scaling to target height, grounding `min_y = 0`, centering XZ)
/// by wrapping root nodes inside `NormalizedRoot`, then downscales embedded textures to `max_dim`.
pub fn normalize_and_optimize_glb(
    input_path: &Path,
    output_path: &Path,
    target_height_meters: Option<f32>,
    ground_to_zero: bool,
    center_xz: bool,
    max_dim: u32,
) -> Result<NormalizeGlbReport, GlbError> {
    let before = inspect_glb(input_path)?;
    let scale = match target_height_meters {
        Some(h) if h > 0.05 && before.dimensions_meters[1] > 1e-4 => h / before.dimensions_meters[1],
        _ => 1.0,
    };
    let tx = if center_xz {
        -0.5 * (before.bounds_min[0] + before.bounds_max[0]) * scale
    } else {
        0.0
    };
    let ty = if ground_to_zero {
        -before.bounds_min[1] * scale
    } else {
        0.0
    };
    let tz = if center_xz {
        -0.5 * (before.bounds_min[2] + before.bounds_max[2]) * scale
    } else {
        0.0
    };

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    if (scale - 1.0).abs() > 1e-4 || tx.abs() > 1e-4 || ty.abs() > 1e-4 || tz.abs() > 1e-4 {
        let raw = fs::read(input_path)?;
        let (mut json, bin) = read_glb_chunks(&raw)?;
        let scene_idx = json.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
        let old_roots: Vec<Value> = json
            .get("scenes")
            .and_then(Value::as_array)
            .and_then(|s| s.get(scene_idx))
            .and_then(|sc| sc.get("nodes"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let new_root = json!({
            "name": "NormalizedRoot",
            "scale": [scale, scale, scale],
            "translation": [tx, ty, tz],
            "children": old_roots
        });

        let nodes_arr = json
            .get_mut("nodes")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| GlbError::InvalidGlb("GLB has no nodes array".into()))?;
        let new_idx = nodes_arr.len();
        nodes_arr.push(new_root);

        if let Some(scenes) = json.get_mut("scenes").and_then(Value::as_array_mut) {
            if let Some(sc) = scenes.get_mut(scene_idx) {
                sc["nodes"] = json!([new_idx]);
            }
        }
        write_glb_chunks(output_path, &json, &bin)?;
    } else if input_path != output_path {
        fs::copy(input_path, output_path)?;
    }

    let opt = optimize_glb_textures(output_path, output_path, max_dim)?;
    let after = inspect_glb(output_path)?;

    Ok(NormalizeGlbReport {
        input: input_path.display().to_string(),
        output: output_path.display().to_string(),
        scale_applied: (scale * 10000.0).round() / 10000.0,
        translation_applied: [
            (tx * 1000.0).round() / 1000.0,
            (ty * 1000.0).round() / 1000.0,
            (tz * 1000.0).round() / 1000.0,
        ],
        before_dimensions_meters: before.dimensions_meters,
        after_dimensions_meters: after.dimensions_meters,
        after_ground_y_offset: after.ground_y_offset,
        textures_resized: opt.textures_resized,
        after_vram_mb: after.estimated_vram_mb,
    })
}

// --- Minimal Spec-Compliant Binary GLB v2 Builder (for sample character & hallway) ---

struct GlbBuilder {
    bin: Vec<u8>,
    buffer_views: Vec<Value>,
    accessors: Vec<Value>,
    materials: Vec<Value>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
    root_nodes: Vec<usize>,
}

impl GlbBuilder {
    fn new() -> Self {
        Self {
            bin: Vec::new(),
            buffer_views: Vec::new(),
            accessors: Vec::new(),
            materials: Vec::new(),
            meshes: Vec::new(),
            nodes: Vec::new(),
            root_nodes: Vec::new(),
        }
    }

    fn pad4(&mut self) {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
    }

    fn add_material(
        &mut self,
        name: &str,
        base_color: [f32; 4],
        metallic: f32,
        roughness: f32,
        emissive: [f32; 3],
    ) -> usize {
        let idx = self.materials.len();
        self.materials.push(json!({
            "name": name,
            "pbrMetallicRoughness": {
                "baseColorFactor": base_color,
                "metallicFactor": metallic,
                "roughnessFactor": roughness
            },
            "emissiveFactor": emissive
        }));
        idx
    }

    fn add_box_mesh(&mut self, name: &str, sx: f32, sy: f32, sz: f32, mat_idx: usize) -> usize {
        let (hx, hy, hz) = (sx * 0.5, sy * 0.5, sz * 0.5);
        // 6 faces * 4 vertices with flat normals + world-scaled TEXCOORD_0 UVs
        let faces: [([f32; 3], [[f32; 3]; 4], [[f32; 2]; 4]); 6] = [
            // +Z front
            ([0.0, 0.0, 1.0], [[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]], [[0.0, 0.0], [sx, 0.0], [sx, sy], [0.0, sy]]),
            // -Z back
            ([0.0, 0.0, -1.0], [[hx, -hy, -hz], [-hx, -hy, -hz], [-hx, hy, -hz], [hx, hy, -hz]], [[0.0, 0.0], [sx, 0.0], [sx, sy], [0.0, sy]]),
            // +X right
            ([1.0, 0.0, 0.0], [[hx, -hy, hz], [hx, -hy, -hz], [hx, hy, -hz], [hx, hy, hz]], [[0.0, 0.0], [sz, 0.0], [sz, sy], [0.0, sy]]),
            // -X left
            ([-1.0, 0.0, 0.0], [[-hx, -hy, -hz], [-hx, -hy, hz], [-hx, hy, hz], [-hx, hy, -hz]], [[0.0, 0.0], [sz, 0.0], [sz, sy], [0.0, sy]]),
            // +Y top
            ([0.0, 1.0, 0.0], [[-hx, hy, hz], [hx, hy, hz], [hx, hy, -hz], [-hx, hy, -hz]], [[0.0, 0.0], [sx, 0.0], [sx, sz], [0.0, sz]]),
            // -Y bottom
            ([0.0, -1.0, 0.0], [[-hx, -hy, -hz], [hx, -hy, -hz], [hx, -hy, hz], [-hx, -hy, hz]], [[0.0, 0.0], [sx, 0.0], [sx, sz], [0.0, sz]]),
        ];

        let mut positions = Vec::<f32>::with_capacity(72);
        let mut normals = Vec::<f32>::with_capacity(72);
        let mut uvs = Vec::<f32>::with_capacity(48);
        let mut indices = Vec::<u16>::with_capacity(36);

        for (fi, (n, verts, face_uvs)) in faces.iter().enumerate() {
            let base = (fi * 4) as u16;
            for (v, uv) in verts.iter().zip(face_uvs.iter()) {
                positions.extend_from_slice(v);
                normals.extend_from_slice(n);
                uvs.extend_from_slice(uv);
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }

        self.push_indexed_mesh(
            name,
            &positions,
            &normals,
            &uvs,
            &indices,
            [-hx, -hy, -hz],
            [hx, hy, hz],
            mat_idx,
        )
    }

    fn push_indexed_mesh(
        &mut self,
        name: &str,
        positions: &[f32],
        normals: &[f32],
        uvs: &[f32],
        indices: &[u16],
        min_p: [f32; 3],
        max_p: [f32; 3],
        mat_idx: usize,
    ) -> usize {
        let v_count = positions.len() / 3;

        self.pad4();
        let pos_off = self.bin.len();
        for f in positions {
            self.bin.extend_from_slice(&f.to_le_bytes());
        }
        let pos_len = self.bin.len() - pos_off;
        let pos_bv = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len, "target": 34962
        }));
        let pos_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": pos_bv,
            "componentType": 5126,
            "count": v_count,
            "type": "VEC3",
            "min": min_p,
            "max": max_p
        }));

        self.pad4();
        let nrm_off = self.bin.len();
        for f in normals {
            self.bin.extend_from_slice(&f.to_le_bytes());
        }
        let nrm_len = self.bin.len() - nrm_off;
        let nrm_bv = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0, "byteOffset": nrm_off, "byteLength": nrm_len, "target": 34962
        }));
        let nrm_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": nrm_bv,
            "componentType": 5126,
            "count": v_count,
            "type": "VEC3"
        }));

        self.pad4();
        let uv_off = self.bin.len();
        for f in uvs {
            self.bin.extend_from_slice(&f.to_le_bytes());
        }
        let uv_len = self.bin.len() - uv_off;
        let uv_bv = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0, "byteOffset": uv_off, "byteLength": uv_len, "target": 34962
        }));
        let uv_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": uv_bv,
            "componentType": 5126,
            "count": v_count,
            "type": "VEC2"
        }));

        self.pad4();
        let idx_off = self.bin.len();
        for i in indices {
            self.bin.extend_from_slice(&i.to_le_bytes());
        }
        let idx_len = self.bin.len() - idx_off;
        let idx_bv = self.buffer_views.len();
        self.buffer_views.push(json!({
            "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len, "target": 34963
        }));
        let idx_acc = self.accessors.len();
        self.accessors.push(json!({
            "bufferView": idx_bv,
            "componentType": 5123,
            "count": indices.len(),
            "type": "SCALAR"
        }));

        let mesh_idx = self.meshes.len();
        self.meshes.push(json!({
            "name": name,
            "primitives": [{
                "attributes": { "POSITION": pos_acc, "NORMAL": nrm_acc, "TEXCOORD_0": uv_acc },
                "indices": idx_acc,
                "material": mat_idx
            }]
        }));
        mesh_idx
    }

    /// Generates a smooth tapered organic limb/torso lathe mesh centered at Y=0 with smooth normals + UVs.
    fn add_lathe_limb_mesh(
        &mut self,
        name: &str,
        radius_top: f32,
        radius_mid: f32,
        radius_bot: f32,
        length: f32,
        radial_segments: usize,
        ring_segments: usize,
        scale_z: f32,
        mat_idx: usize,
    ) -> usize {
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::new();
        let mut min_p = Vec3::splat(f32::MAX);
        let mut max_p = Vec3::splat(f32::MIN);

        let rings = ring_segments.max(2);
        let segs = radial_segments.max(6);
        let hy = length * 0.5;

        for r in 0..=rings {
            let v = r as f32 / rings as f32;
            let y = -hy + v * length;
            // Smooth quadratic blend through bot -> mid -> top
            let rad = (1.0 - v) * (1.0 - v) * radius_bot
                + 2.0 * (1.0 - v) * v * radius_mid
                + v * v * radius_top;
            let cap_round = (v * std::f32::consts::PI).sin().powf(0.18).max(0.28);
            let rx = rad * cap_round;
            let rz = rx * scale_z;
            for s in 0..=segs {
                let u = s as f32 / segs as f32;
                let theta = u * std::f32::consts::TAU;
                let ct = theta.cos();
                let st = theta.sin();
                let px = ct * rx;
                let pz = st * rz;
                let p = Vec3::new(px, y, pz);
                min_p = min_p.min(p);
                max_p = max_p.max(p);
                positions.extend_from_slice(&[px, y, pz]);
                let n = Vec3::new(ct / rx.max(0.001), (v - 0.5) * 0.15, st / rz.max(0.001)).normalize_or_zero();
                normals.extend_from_slice(&[n.x, n.y, n.z]);
                uvs.extend_from_slice(&[u, v]);
            }
        }

        let stride = segs + 1;
        for r in 0..rings {
            for s in 0..segs {
                let a = (r * stride + s) as u16;
                let b = a + 1;
                let c = ((r + 1) * stride + s) as u16;
                let d = c + 1;
                indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }

        self.push_indexed_mesh(
            name,
            &positions,
            &normals,
            &uvs,
            &indices,
            min_p.to_array(),
            max_p.to_array(),
            mat_idx,
        )
    }

    /// Generates a smooth UV-mapped ellipsoid mesh (used for sculpted heads, shoulders, eyes, hands).
    fn add_ellipsoid_mesh(
        &mut self,
        name: &str,
        rx: f32,
        ry: f32,
        rz: f32,
        segs_u: usize,
        segs_v: usize,
        mat_idx: usize,
    ) -> usize {
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let mut indices = Vec::new();

        for iv in 0..=segs_v {
            let v = iv as f32 / segs_v as f32;
            let phi = v * std::f32::consts::PI;
            let sp = phi.sin();
            let cp = phi.cos();
            for iu in 0..=segs_u {
                let u = iu as f32 / segs_u as f32;
                let theta = u * std::f32::consts::TAU;
                let nx = sp * theta.cos();
                let ny = cp;
                let nz = sp * theta.sin();
                positions.extend_from_slice(&[nx * rx, ny * ry, nz * rz]);
                let n = Vec3::new(nx / rx.max(0.001), ny / ry.max(0.001), nz / rz.max(0.001)).normalize_or_zero();
                normals.extend_from_slice(&[n.x, n.y, n.z]);
                uvs.extend_from_slice(&[u, v]);
            }
        }

        let stride = segs_u + 1;
        for iv in 0..segs_v {
            for iu in 0..segs_u {
                let a = (iv * stride + iu) as u16;
                let b = a + 1;
                let c = ((iv + 1) * stride + iu) as u16;
                let d = c + 1;
                indices.extend_from_slice(&[a, b, c, b, d, c]);
            }
        }

        self.push_indexed_mesh(
            name,
            &positions,
            &normals,
            &uvs,
            &indices,
            [-rx, -ry, -rz],
            [rx, ry, rz],
            mat_idx,
        )
    }

    fn add_node(
        &mut self,
        name: &str,
        translation: [f32; 3],
        mesh: Option<usize>,
        children: Vec<usize>,
    ) -> usize {
        let idx = self.nodes.len();
        let mut node = json!({
            "name": name,
            "translation": translation
        });
        if let Some(m) = mesh {
            node["mesh"] = json!(m);
        }
        if !children.is_empty() {
            node["children"] = json!(children);
        }
        self.nodes.push(node);
        idx
    }

    fn write(&self, path: &Path) -> Result<(), GlbError> {
        let doc = json!({
            "asset": { "version": "2.0", "generator": "fastermilender-core" },
            "scene": 0,
            "scenes": [{ "nodes": self.root_nodes }],
            "nodes": self.nodes,
            "meshes": self.meshes,
            "materials": self.materials,
            "accessors": self.accessors,
            "bufferViews": self.buffer_views,
            "buffers": [{ "byteLength": self.bin.len() }]
        });
        write_glb_chunks(path, &doc, &self.bin)
    }
}

/// Generates a sculpted, smooth-normal, UV-mapped humanoid `.glb` (~1.75m * height_scale, y=0 grounded)
/// with the canonical Mixamo-friendly hierarchy (`Hips`, `Chest`, `Neck`, `Head`, `LeftEye`, `RightEye`, arms, legs).
pub fn generate_character_variant_glb(
    path: &Path,
    jacket_rgb: [f32; 3],
    skin_rgb: [f32; 3],
    hair_rgb: [f32; 3],
    height_scale: f32,
) -> Result<(), GlbError> {
    let mut b = GlbBuilder::new();
    let s = height_scale.clamp(0.8, 1.2);
    let mat_skin = b.add_material("Skin_Face", [skin_rgb[0], skin_rgb[1], skin_rgb[2], 1.0], 0.0, 0.56, [0.0, 0.0, 0.0]);
    let mat_jacket = b.add_material("Jacket_Cloth", [jacket_rgb[0], jacket_rgb[1], jacket_rgb[2], 1.0], 0.06, 0.74, [0.0, 0.0, 0.0]);
    let mat_pants = b.add_material("Trousers", [0.08, 0.09, 0.11, 1.0], 0.04, 0.82, [0.0, 0.0, 0.0]);
    let mat_hair = b.add_material("Hair_Dark", [hair_rgb[0], hair_rgb[1], hair_rgb[2], 1.0], 0.10, 0.48, [0.0, 0.0, 0.0]);
    let mat_eye = b.add_material("Eye_Gloss", [0.04, 0.04, 0.05, 1.0], 0.35, 0.05, [0.0, 0.0, 0.0]);
    let mat_shoe = b.add_material("Shoes_Leather", [0.05, 0.04, 0.04, 1.0], 0.22, 0.35, [0.0, 0.0, 0.0]);

    let thigh_mesh = b.add_lathe_limb_mesh("ThighMesh", 0.095 * s, 0.082 * s, 0.068 * s, 0.44 * s, 12, 5, 1.05, mat_pants);
    let calf_mesh = b.add_lathe_limb_mesh("CalfMesh", 0.068 * s, 0.066 * s, 0.048 * s, 0.42 * s, 12, 5, 1.0, mat_pants);
    let shoe_mesh = b.add_ellipsoid_mesh("ShoeMesh", 0.072 * s, 0.048 * s, 0.138 * s, 12, 6, mat_shoe);

    let l_shoe = b.add_node("LeftFoot", [0.0, -0.44 * s, 0.042 * s], Some(shoe_mesh), vec![]);
    let r_shoe = b.add_node("RightFoot", [0.0, -0.44 * s, 0.042 * s], Some(shoe_mesh), vec![]);
    let l_calf = b.add_node("LeftCalf", [0.0, -0.41 * s, 0.0], Some(calf_mesh), vec![]);
    let r_calf = b.add_node("RightCalf", [0.0, -0.41 * s, 0.0], Some(calf_mesh), vec![]);
    let l_leg_geo = b.add_node("LeftLegGeo", [0.0, -0.22 * s, 0.0], Some(thigh_mesh), vec![l_calf, l_shoe]);
    let r_leg_geo = b.add_node("RightLegGeo", [0.0, -0.22 * s, 0.0], Some(thigh_mesh), vec![r_calf, r_shoe]);
    let l_leg = b.add_node("LeftLeg", [0.105 * s, -0.04 * s, 0.0], None, vec![l_leg_geo]);
    let r_leg = b.add_node("RightLeg", [-0.105 * s, -0.04 * s, 0.0], None, vec![r_leg_geo]);

    let pelvis_mesh = b.add_ellipsoid_mesh("PelvisMesh", 0.185 * s, 0.11 * s, 0.12 * s, 14, 7, mat_pants);
    let torso_mesh = b.add_lathe_limb_mesh("TorsoMesh", 0.215 * s, 0.185 * s, 0.165 * s, 0.50 * s, 16, 7, 0.62, mat_jacket);
    let neck_mesh = b.add_lathe_limb_mesh("NeckMesh", 0.056 * s, 0.054 * s, 0.062 * s, 0.11 * s, 10, 4, 1.0, mat_skin);
    let head_mesh = b.add_ellipsoid_mesh("HeadMesh", 0.105 * s, 0.132 * s, 0.116 * s, 16, 10, mat_skin);
    let nose_mesh = b.add_ellipsoid_mesh("NoseMesh", 0.017 * s, 0.028 * s, 0.026 * s, 8, 6, mat_skin);
    let hair_mesh = b.add_ellipsoid_mesh("HairMesh", 0.114 * s, 0.088 * s, 0.124 * s, 14, 8, mat_hair);
    let eye_mesh = b.add_ellipsoid_mesh("EyeMesh", 0.017 * s, 0.012 * s, 0.011 * s, 8, 6, mat_eye);
    let brow_mesh = b.add_ellipsoid_mesh("BrowMesh", 0.022 * s, 0.0055 * s, 0.010 * s, 8, 5, mat_hair);
    let mouth_mesh = b.add_ellipsoid_mesh("MouthMesh", 0.021 * s, 0.007 * s, 0.012 * s, 8, 5, mat_eye);
    let shoulder_mesh = b.add_ellipsoid_mesh("ShoulderMesh", 0.072 * s, 0.068 * s, 0.072 * s, 10, 6, mat_jacket);

    let hair = b.add_node("Hair", [0.0, 0.058 * s, -0.012 * s], Some(hair_mesh), vec![]);
    let nose = b.add_node("Nose", [0.0, -0.012 * s, 0.112 * s], Some(nose_mesh), vec![]);
    let l_eye = b.add_node("LeftEye", [0.039 * s, 0.016 * s, 0.101 * s], Some(eye_mesh), vec![]);
    let r_eye = b.add_node("RightEye", [-0.039 * s, 0.016 * s, 0.101 * s], Some(eye_mesh), vec![]);
    let l_brow = b.add_node("LeftBrow", [0.039 * s, 0.038 * s, 0.104 * s], Some(brow_mesh), vec![]);
    let r_brow = b.add_node("RightBrow", [-0.039 * s, 0.038 * s, 0.104 * s], Some(brow_mesh), vec![]);
    let jaw = b.add_node("Jaw", [0.0, -0.056 * s, 0.092 * s], Some(mouth_mesh), vec![]);
    let head = b.add_node(
        "Head",
        [0.0, 0.155 * s, 0.0],
        Some(head_mesh),
        vec![hair, nose, l_eye, r_eye, l_brow, r_brow, jaw],
    );
    let neck = b.add_node("Neck", [0.0, 0.255 * s, 0.0], Some(neck_mesh), vec![head]);

    // 2-bone elbow-hinged arms for analytical IK reaching & natural stride flexion
    let upper_arm_mesh = b.add_lathe_limb_mesh("UpperArmMesh", 0.060 * s, 0.054 * s, 0.048 * s, 0.28 * s, 12, 5, 1.0, mat_jacket);
    let forearm_mesh = b.add_lathe_limb_mesh("ForearmMesh", 0.048 * s, 0.044 * s, 0.038 * s, 0.27 * s, 12, 5, 1.0, mat_jacket);
    let hand_mesh = b.add_ellipsoid_mesh("HandMesh", 0.042 * s, 0.056 * s, 0.034 * s, 10, 6, mat_skin);

    let l_hand = b.add_node("LeftHand", [0.0, -0.28 * s, 0.0], Some(hand_mesh), vec![]);
    let l_forearm_geo = b.add_node("LeftForearmGeo", [0.0, -0.135 * s, 0.0], Some(forearm_mesh), vec![]);
    let l_forearm = b.add_node("LeftForearm", [0.0, -0.27 * s, 0.0], None, vec![l_forearm_geo, l_hand]);
    let l_upper_geo = b.add_node("LeftUpperArmGeo", [0.0, -0.14 * s, 0.0], Some(upper_arm_mesh), vec![]);
    let l_arm = b.add_node("LeftArm", [0.245 * s, 0.195 * s, 0.0], Some(shoulder_mesh), vec![l_upper_geo, l_forearm]);

    let r_hand = b.add_node("RightHand", [0.0, -0.28 * s, 0.0], Some(hand_mesh), vec![]);
    let r_forearm_geo = b.add_node("RightForearmGeo", [0.0, -0.135 * s, 0.0], Some(forearm_mesh), vec![]);
    let r_forearm = b.add_node("RightForearm", [0.0, -0.27 * s, 0.0], None, vec![r_forearm_geo, r_hand]);
    let r_upper_geo = b.add_node("RightUpperArmGeo", [0.0, -0.14 * s, 0.0], Some(upper_arm_mesh), vec![]);
    let r_arm = b.add_node("RightArm", [-0.245 * s, 0.195 * s, 0.0], Some(shoulder_mesh), vec![r_upper_geo, r_forearm]);

    let chest = b.add_node("Chest", [0.0, 0.295 * s, 0.0], Some(torso_mesh), vec![neck, l_arm, r_arm]);
    let hips = b.add_node("Hips", [0.0, 0.94 * s, 0.0], Some(pelvis_mesh), vec![chest, l_leg, r_leg]);
    let root = b.add_node("CharacterRoot", [0.0, 0.0, 0.0], None, vec![hips]);
    b.root_nodes.push(root);
    b.write(path)
}

pub fn generate_sample_character_glb(path: &Path) -> Result<(), GlbError> {
    generate_character_variant_glb(path, [0.14, 0.18, 0.25], [0.76, 0.56, 0.45], [0.07, 0.05, 0.04], 1.0)
}

/// Generates a moody rain-slicked alley environment `.glb` with brick walls, crate props, and sodium streetlamp.
pub fn generate_sample_alley_glb(path: &Path) -> Result<(), GlbError> {
    let mut b = GlbBuilder::new();
    let mat_asphalt = b.add_material("Wet_Asphalt", [0.08, 0.09, 0.11, 1.0], 0.25, 0.24, [0.0, 0.0, 0.0]);
    let mat_brick = b.add_material("Alley_Brick", [0.24, 0.15, 0.14, 1.0], 0.0, 0.90, [0.0, 0.0, 0.0]);
    let mat_metal = b.add_material("Dark_Metal", [0.14, 0.16, 0.18, 1.0], 0.78, 0.36, [0.0, 0.0, 0.0]);
    let mat_dumpster = b.add_material("Dumpster_Green", [0.09, 0.17, 0.13, 1.0], 0.38, 0.60, [0.0, 0.0, 0.0]);
    let mat_lamp = b.add_material("Sodium_Lamp", [1.0, 0.78, 0.42, 1.0], 0.0, 0.15, [0.95, 0.68, 0.28]);

    let road = b.add_box_mesh("Road", 4.6, 0.1, 14.0, mat_asphalt);
    let wall = b.add_box_mesh("BrickWall", 0.25, 5.2, 14.0, mat_brick);
    let end_wall = b.add_box_mesh("AlleyEnd", 4.6, 5.2, 0.25, mat_brick);
    let dumpster = b.add_box_mesh("Dumpster", 1.15, 1.15, 1.85, mat_dumpster);
    let pole = b.add_box_mesh("LampPole", 0.10, 4.2, 0.10, mat_metal);
    let arm = b.add_box_mesh("LampArm", 1.1, 0.08, 0.10, mat_metal);
    let bulb = b.add_box_mesh("LampBulb", 0.38, 0.09, 0.20, mat_lamp);

    let children = vec![
        b.add_node("Road", [0.0, -0.05, 0.0], Some(road), vec![]),
        b.add_node("LeftBrick", [-2.25, 2.6, 0.0], Some(wall), vec![]),
        b.add_node("RightBrick", [2.25, 2.6, 0.0], Some(wall), vec![]),
        b.add_node("AlleyEnd", [0.0, 2.6, 5.8], Some(end_wall), vec![]),
        b.add_node("Dumpster", [-1.45, 0.58, 1.5], Some(dumpster), vec![]),
        b.add_node("LampPole", [1.85, 2.1, 2.2], Some(pole), vec![]),
        b.add_node("LampArm", [1.32, 4.16, 2.2], Some(arm), vec![]),
        b.add_node("StreetLamp", [0.92, 4.08, 2.2], Some(bulb), vec![]),
    ];
    let root = b.add_node("AlleyRoot", [0.0, 0.0, 0.0], None, children);
    b.root_nodes.push(root);
    b.write(path)
}

/// Generates a claustrophobic steel elevator cabin `.glb` with ajar sliding doors and ceiling strip light.
pub fn generate_sample_elevator_glb(path: &Path) -> Result<(), GlbError> {
    let mut b = GlbBuilder::new();
    let mat_floor = b.add_material("Elevator_Floor", [0.14, 0.15, 0.17, 1.0], 0.42, 0.44, [0.0, 0.0, 0.0]);
    let mat_steel = b.add_material("Brushed_Steel", [0.36, 0.39, 0.43, 1.0], 0.82, 0.28, [0.0, 0.0, 0.0]);
    let mat_door = b.add_material("Door_Steel", [0.26, 0.29, 0.33, 1.0], 0.88, 0.24, [0.0, 0.0, 0.0]);
    let mat_strip = b.add_material("Ceiling_Strip", [0.95, 0.28, 0.28, 1.0], 0.0, 0.18, [0.92, 0.16, 0.16]);
    let mat_void = b.add_material("Shaft_Dark", [0.01, 0.01, 0.02, 1.0], 0.0, 1.0, [0.0, 0.0, 0.0]);

    let floor = b.add_box_mesh("Floor", 2.4, 0.1, 2.8, mat_floor);
    let ceil = b.add_box_mesh("Ceiling", 2.4, 0.1, 2.8, mat_steel);
    let side = b.add_box_mesh("SideWall", 0.08, 2.6, 2.8, mat_steel);
    let back = b.add_box_mesh("BackWall", 2.4, 2.6, 0.08, mat_steel);
    let door_panel = b.add_box_mesh("DoorPanel", 0.72, 2.35, 0.06, mat_door);
    let strip = b.add_box_mesh("StripLight", 1.5, 0.05, 0.22, mat_strip);
    let shaft = b.add_box_mesh("ShaftVoid", 1.4, 2.4, 0.08, mat_void);

    let children = vec![
        b.add_node("Floor", [0.0, -0.05, 0.0], Some(floor), vec![]),
        b.add_node("Ceiling", [0.0, 2.60, 0.0], Some(ceil), vec![]),
        b.add_node("LeftWall", [-1.20, 1.30, 0.0], Some(side), vec![]),
        b.add_node("RightWall", [1.20, 1.30, 0.0], Some(side), vec![]),
        b.add_node("BackWall", [0.0, 1.30, -1.40], Some(back), vec![]),
        b.add_node("DoorLeft", [-0.62, 1.18, 1.36], Some(door_panel), vec![]),
        b.add_node("DoorRight", [0.68, 1.18, 1.36], Some(door_panel), vec![]),
        b.add_node("ShaftGap", [0.0, 1.2, 1.52], Some(shaft), vec![]),
        b.add_node("EmergencyStrip", [0.0, 2.52, 0.0], Some(strip), vec![]),
    ];
    let root = b.add_node("ElevatorRoot", [0.0, 0.0, 0.0], None, children);
    b.root_nodes.push(root);
    b.write(path)
}

/// Generates a moody basement hallway `.glb` with a proper hinged pivot node (`BasementDoorHinge`)
/// containing both `BasementDoor` and `DoorHandle` so rotating Y swings the door realistically!
pub fn generate_sample_hallway_glb(path: &Path) -> Result<(), GlbError> {
    let mut b = GlbBuilder::new();
    let mat_floor = b.add_material("Wood_Floor", [0.18, 0.14, 0.10, 1.0], 0.04, 0.62, [0.0, 0.0, 0.0]);
    let mat_wall = b.add_material("Plaster_Wall", [0.25, 0.26, 0.29, 1.0], 0.0, 0.88, [0.0, 0.0, 0.0]);
    let mat_trim = b.add_material("Dark_Wood_Trim", [0.11, 0.08, 0.06, 1.0], 0.06, 0.58, [0.0, 0.0, 0.0]);
    let mat_door = b.add_material("Basement_Door", [0.21, 0.13, 0.09, 1.0], 0.10, 0.52, [0.0, 0.0, 0.0]);
    let mat_brass = b.add_material("Brass_Handle", [0.82, 0.64, 0.24, 1.0], 0.94, 0.20, [0.0, 0.0, 0.0]);
    let mat_bulb = b.add_material("Ceiling_Bulb", [1.0, 0.88, 0.72, 1.0], 0.0, 0.2, [0.90, 0.76, 0.48]);

    let floor_m = b.add_box_mesh("Floor", 3.4, 0.1, 10.0, mat_floor);
    let ceil_m = b.add_box_mesh("Ceiling", 3.4, 0.1, 10.0, mat_wall);
    let wall_m = b.add_box_mesh("SideWall", 0.15, 3.0, 10.0, mat_wall);
    let back_m = b.add_box_mesh("BackWall", 3.4, 3.0, 0.15, mat_wall);
    let door_m = b.add_box_mesh("BasementDoor", 1.05, 2.22, 0.08, mat_door);
    let frame_side_m = b.add_box_mesh("DoorFrameSide", 0.10, 2.32, 0.18, mat_trim);
    let frame_top_m = b.add_box_mesh("DoorFrameTop", 1.25, 0.10, 0.18, mat_trim);
    let knob_m = b.add_ellipsoid_mesh("DoorHandle", 0.045, 0.045, 0.075, 10, 6, mat_brass);
    let fixture_m = b.add_box_mesh("CeilingFixture", 0.35, 0.08, 0.35, mat_bulb);
    let baseboard_m = b.add_box_mesh("Baseboard", 0.06, 0.14, 10.0, mat_trim);

    let handle_node = b.add_node("DoorHandle", [0.90, -0.09, -0.08], Some(knob_m), vec![]);
    let door_node = b.add_node("BasementDoor", [0.525, 0.0, 0.0], Some(door_m), vec![]);
    let door_hinge = b.add_node("BasementDoorHinge", [-0.525, 1.11, 2.48], None, vec![door_node, handle_node]);

    let children = vec![
        b.add_node("Floor", [0.0, -0.05, 0.0], Some(floor_m), vec![]),
        b.add_node("Ceiling", [0.0, 2.95, 0.0], Some(ceil_m), vec![]),
        b.add_node("LeftWall", [-1.68, 1.45, 0.0], Some(wall_m), vec![]),
        b.add_node("RightWall", [1.68, 1.45, 0.0], Some(wall_m), vec![]),
        b.add_node("BaseboardLeft", [-1.58, 0.07, 0.0], Some(baseboard_m), vec![]),
        b.add_node("BaseboardRight", [1.58, 0.07, 0.0], Some(baseboard_m), vec![]),
        b.add_node("EndWall", [0.0, 1.45, 2.6], Some(back_m), vec![]),
        door_hinge,
        b.add_node("DoorFrameL", [-0.57, 1.16, 2.50], Some(frame_side_m), vec![]),
        b.add_node("DoorFrameR", [0.57, 1.16, 2.50], Some(frame_side_m), vec![]),
        b.add_node("DoorFrameTop", [0.0, 2.27, 2.50], Some(frame_top_m), vec![]),
        b.add_node("HallwayLamp", [0.0, 2.86, 1.1], Some(fixture_m), vec![]),
    ];

    let root = b.add_node("HallwayRoot", [0.0, 0.0, 0.0], None, children);
    b.root_nodes.push(root);
    b.write(path)
}

/// Generates a minimal valid glTF 2.0 `.glb` containing real keyframe animation clips
/// (`idle_subtle`, `nervous_glance`) targeting `Chest` and `Head` quaternion rotations.
pub fn generate_sample_mocap_glb(path: &Path) -> Result<(), GlbError> {
    let times: [f32; 5] = [0.0, 0.5, 1.0, 1.5, 2.0];
    let q_chest: [[f32; 4]; 5] = [
        Quat::from_rotation_x(0.03).to_array(),
        Quat::from_rotation_x(0.06).to_array(),
        Quat::from_rotation_x(0.02).to_array(),
        Quat::from_rotation_x(0.05).to_array(),
        Quat::from_rotation_x(0.03).to_array(),
    ];
    let q_head: [[f32; 4]; 5] = [
        Quat::from_rotation_y(0.0).to_array(),
        Quat::from_rotation_y(0.32).to_array(),
        Quat::from_rotation_y(0.0).to_array(),
        Quat::from_rotation_y(-0.34).to_array(),
        Quat::from_rotation_y(0.0).to_array(),
    ];

    let mut bin = Vec::new();
    let t_off = bin.len();
    for t in &times {
        bin.extend_from_slice(&t.to_le_bytes());
    }
    let t_len = bin.len() - t_off;

    let c_off = bin.len();
    for q in &q_chest {
        for f in q {
            bin.extend_from_slice(&f.to_le_bytes());
        }
    }
    let c_len = bin.len() - c_off;

    let h_off = bin.len();
    for q in &q_head {
        for f in q {
            bin.extend_from_slice(&f.to_le_bytes());
        }
    }
    let h_len = bin.len() - h_off;

    let doc = json!({
        "asset": { "version": "2.0", "generator": "fastermilender-core" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "name": "Chest", "children": [1] },
            { "name": "Head" }
        ],
        "bufferViews": [
            { "buffer": 0, "byteOffset": t_off, "byteLength": t_len },
            { "buffer": 0, "byteOffset": c_off, "byteLength": c_len },
            { "buffer": 0, "byteOffset": h_off, "byteLength": h_len }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 5, "type": "SCALAR", "min": [0.0], "max": [2.0] },
            { "bufferView": 1, "componentType": 5126, "count": 5, "type": "VEC4" },
            { "bufferView": 2, "componentType": 5126, "count": 5, "type": "VEC4" }
        ],
        "animations": [
            {
                "name": "idle_subtle",
                "samplers": [{ "input": 0, "interpolation": "LINEAR", "output": 1 }],
                "channels": [{ "sampler": 0, "target": { "node": 0, "path": "rotation" } }]
            },
            {
                "name": "nervous_glance",
                "samplers": [{ "input": 0, "interpolation": "LINEAR", "output": 2 }],
                "channels": [{ "sampler": 0, "target": { "node": 1, "path": "rotation" } }]
            }
        ],
        "buffers": [{ "byteLength": bin.len() }]
    });
    write_glb_chunks(path, &doc, &bin)
}

/// Generates an abandoned subway platform `.glb` with pillars, safety strip, sign, and approaching train headlight.
pub fn generate_sample_subway_glb(path: &Path) -> Result<(), GlbError> {
    let mut b = GlbBuilder::new();
    let mat_floor = b.add_material("Concrete_Platform", [0.18, 0.19, 0.21, 1.0], 0.08, 0.72, [0.0, 0.0, 0.0]);
    let mat_strip = b.add_material("Safety_Yellow", [0.82, 0.68, 0.14, 1.0], 0.04, 0.65, [0.0, 0.0, 0.0]);
    let mat_wall = b.add_material("Tile_Wall", [0.22, 0.25, 0.27, 1.0], 0.12, 0.48, [0.0, 0.0, 0.0]);
    let mat_metal = b.add_material("Dark_Pillar", [0.14, 0.16, 0.19, 1.0], 0.65, 0.42, [0.0, 0.0, 0.0]);
    let mat_sign = b.add_material("Subway_Sign", [0.76, 0.96, 0.90, 1.0], 0.0, 0.2, [0.65, 0.92, 0.84]);
    let mat_headlight = b.add_material("Train_Headlight", [1.0, 0.94, 0.78, 1.0], 0.0, 0.1, [0.98, 0.88, 0.64]);

    let platform = b.add_box_mesh("Platform", 5.2, 0.1, 14.0, mat_floor);
    let strip = b.add_box_mesh("SafetyStrip", 0.18, 0.02, 14.0, mat_strip);
    let wall = b.add_box_mesh("TunnelWall", 0.2, 3.6, 14.0, mat_wall);
    let end_wall = b.add_box_mesh("TunnelEnd", 5.4, 3.6, 0.2, mat_wall);
    let ceil = b.add_box_mesh("TunnelCeiling", 5.4, 0.15, 14.0, mat_metal);
    let pillar = b.add_box_mesh("Pillar", 0.28, 3.5, 0.28, mat_metal);
    let sign = b.add_box_mesh("SubwaySign", 1.6, 0.28, 0.12, mat_sign);
    let headlight = b.add_ellipsoid_mesh("TrainHeadlight", 0.36, 0.36, 0.22, 10, 6, mat_headlight);

    let children = vec![
        b.add_node("Platform", [0.0, -0.05, 0.0], Some(platform), vec![]),
        b.add_node("SafetyStrip", [1.55, 0.01, 0.0], Some(strip), vec![]),
        b.add_node("TunnelWallLeft", [-2.55, 1.8, 0.0], Some(wall), vec![]),
        b.add_node("TunnelWallRight", [2.55, 1.8, 0.0], Some(wall), vec![]),
        b.add_node("TunnelEnd", [0.0, 1.8, 6.9], Some(end_wall), vec![]),
        b.add_node("TunnelCeiling", [0.0, 3.55, 0.0], Some(ceil), vec![]),
        b.add_node("Pillar1", [-1.05, 1.75, 1.2], Some(pillar), vec![]),
        b.add_node("Pillar2", [-1.05, 1.75, 4.2], Some(pillar), vec![]),
        b.add_node("SubwaySign", [0.0, 2.85, 2.6], Some(sign), vec![]),
        b.add_node("TrainHeadlight", [1.4, 1.35, 5.8], Some(headlight), vec![]),
    ];
    let root = b.add_node("SubwayRoot", [0.0, 0.0, 0.0], None, children);
    b.root_nodes.push(root);
    b.write(path)
}

/// Generates a claustrophobic CCTV security room `.glb` with 3 independent emissive monitors and a hinged door.
pub fn generate_sample_security_room_glb(path: &Path) -> Result<(), GlbError> {
    let mut b = GlbBuilder::new();
    let mat_floor = b.add_material("Tile_Floor", [0.16, 0.17, 0.19, 1.0], 0.12, 0.56, [0.0, 0.0, 0.0]);
    let mat_wall = b.add_material("Plaster_Wall", [0.23, 0.25, 0.28, 1.0], 0.0, 0.85, [0.0, 0.0, 0.0]);
    let mat_desk = b.add_material("Console_Metal", [0.12, 0.14, 0.17, 1.0], 0.58, 0.42, [0.0, 0.0, 0.0]);
    let mat_door = b.add_material("Security_Door", [0.22, 0.24, 0.27, 1.0], 0.72, 0.35, [0.0, 0.0, 0.0]);
    let mat_brass = b.add_material("Steel_Handle", [0.78, 0.82, 0.86, 1.0], 0.90, 0.22, [0.0, 0.0, 0.0]);
    let mat_mon_l = b.add_material("Monitor_Left", [0.35, 0.85, 0.92, 1.0], 0.0, 0.15, [0.24, 0.72, 0.84]);
    let mat_mon_c = b.add_material("Monitor_Center", [0.46, 0.95, 0.78, 1.0], 0.0, 0.15, [0.32, 0.86, 0.65]);
    let mat_mon_r = b.add_material("Monitor_Right", [0.42, 0.76, 0.96, 1.0], 0.0, 0.15, [0.28, 0.62, 0.92]);
    let mat_alarm = b.add_material("Alarm_Bulb", [1.0, 0.24, 0.24, 1.0], 0.0, 0.15, [0.95, 0.18, 0.18]);

    let floor = b.add_box_mesh("Floor", 4.0, 0.1, 5.2, mat_floor);
    let ceil = b.add_box_mesh("Ceiling", 4.0, 0.1, 5.2, mat_wall);
    let side = b.add_box_mesh("SideWall", 0.15, 2.9, 5.2, mat_wall);
    let back = b.add_box_mesh("BackWall", 4.0, 2.9, 0.15, mat_wall);
    let desk = b.add_box_mesh("ConsoleDesk", 2.8, 0.82, 0.78, mat_desk);
    let mon_l = b.add_box_mesh("MonLeft", 0.72, 0.48, 0.08, mat_mon_l);
    let mon_c = b.add_box_mesh("MonCenter", 0.78, 0.52, 0.08, mat_mon_c);
    let mon_r = b.add_box_mesh("MonRight", 0.72, 0.48, 0.08, mat_mon_r);
    let alarm = b.add_ellipsoid_mesh("AlarmLight", 0.12, 0.10, 0.12, 10, 6, mat_alarm);
    let sec_door = b.add_box_mesh("SecurityDoor", 0.08, 2.15, 0.98, mat_door);
    let sec_handle = b.add_ellipsoid_mesh("SecurityHandle", 0.055, 0.04, 0.06, 8, 5, mat_brass);

    let handle_node = b.add_node("SecurityHandle", [0.06, -0.08, -0.82], Some(sec_handle), vec![]);
    let door_node = b.add_node("SecurityDoor", [0.0, 0.0, -0.49], Some(sec_door), vec![]);
    let door_hinge = b.add_node("SecurityDoorHinge", [-1.75, 1.1, 0.8], None, vec![door_node, handle_node]);

    let children = vec![
        b.add_node("Floor", [0.0, -0.05, 0.0], Some(floor), vec![]),
        b.add_node("Ceiling", [0.0, 2.95, 0.0], Some(ceil), vec![]),
        b.add_node("LeftWall", [-1.95, 1.45, 0.0], Some(side), vec![]),
        b.add_node("RightWall", [1.95, 1.45, 0.0], Some(side), vec![]),
        b.add_node("BackWall", [0.0, 1.45, 2.55], Some(back), vec![]),
        b.add_node("FrontWall", [0.0, 1.45, -2.55], Some(back), vec![]),
        b.add_node("ConsoleDesk", [0.0, 0.41, 1.95], Some(desk), vec![]),
        b.add_node("MonitorLeft", [-0.88, 1.18, 2.12], Some(mon_l), vec![]),
        b.add_node("MonitorCenter", [0.0, 1.22, 2.16], Some(mon_c), vec![]),
        b.add_node("MonitorRight", [0.88, 1.18, 2.12], Some(mon_r), vec![]),
        b.add_node("AlarmLight", [0.0, 2.82, 0.3], Some(alarm), vec![]),
        door_hinge,
    ];
    let root = b.add_node("SecurityRoomRoot", [0.0, 0.0, 0.0], None, children);
    b.root_nodes.push(root);
    b.write(path)
}

/// Generates an atmospheric woods cabin porch `.glb` with pine trunks, lantern, and hinged cabin door.
pub fn generate_sample_cabin_porch_glb(path: &Path) -> Result<(), GlbError> {
    let mut b = GlbBuilder::new();
    let mat_ground = b.add_material("Forest_Soil", [0.11, 0.13, 0.10, 1.0], 0.0, 0.94, [0.0, 0.0, 0.0]);
    let mat_wood = b.add_material("Cabin_Wood", [0.24, 0.16, 0.10, 1.0], 0.04, 0.72, [0.0, 0.0, 0.0]);
    let mat_door = b.add_material("Cabin_Door_Wood", [0.19, 0.11, 0.07, 1.0], 0.06, 0.60, [0.0, 0.0, 0.0]);
    let mat_pine = b.add_material("Pine_Bark", [0.13, 0.10, 0.08, 1.0], 0.0, 0.95, [0.0, 0.0, 0.0]);
    let mat_brass = b.add_material("Brass_Handle", [0.80, 0.62, 0.25, 1.0], 0.90, 0.25, [0.0, 0.0, 0.0]);
    let mat_lantern = b.add_material("Porch_Lantern", [1.0, 0.78, 0.38, 1.0], 0.0, 0.2, [0.95, 0.66, 0.22]);

    let ground = b.add_box_mesh("ForestGround", 8.0, 0.1, 12.0, mat_ground);
    let deck = b.add_box_mesh("PorchDeck", 4.6, 0.16, 2.8, mat_wood);
    let wall = b.add_box_mesh("CabinWall", 4.6, 3.0, 0.22, mat_wood);
    let door = b.add_box_mesh("CabinDoor", 1.02, 2.22, 0.08, mat_door);
    let knob = b.add_ellipsoid_mesh("CabinHandle", 0.045, 0.045, 0.07, 10, 6, mat_brass);
    let lantern = b.add_ellipsoid_mesh("PorchLantern", 0.12, 0.18, 0.12, 10, 6, mat_lantern);
    let trunk = b.add_lathe_limb_mesh("PineTrunk", 0.18, 0.22, 0.28, 5.2, 10, 5, 1.0, mat_pine);

    let handle_node = b.add_node("CabinHandle", [0.88, -0.08, -0.08], Some(knob), vec![]);
    let door_node = b.add_node("CabinDoor", [0.51, 0.0, 0.0], Some(door), vec![]);
    let door_hinge = b.add_node("CabinDoorHinge", [-0.50, 1.15, 2.35], None, vec![door_node, handle_node]);

    let children = vec![
        b.add_node("ForestGround", [0.0, -0.05, 0.0], Some(ground), vec![]),
        b.add_node("PorchDeck", [0.0, 0.04, 1.5], Some(deck), vec![]),
        b.add_node("CabinWall", [0.0, 1.55, 2.48], Some(wall), vec![]),
        door_hinge,
        b.add_node("PorchLantern", [0.92, 2.02, 2.22], Some(lantern), vec![]),
        b.add_node("PineLeft", [-2.6, 2.55, -0.8], Some(trunk), vec![]),
        b.add_node("PineRight", [2.7, 2.55, -0.3], Some(trunk), vec![]),
    ];
    let root = b.add_node("CabinPorchRoot", [0.0, 0.0, 0.0], None, children);
    b.root_nodes.push(root);
    b.write(path)
}
