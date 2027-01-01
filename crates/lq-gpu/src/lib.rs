//! `lq-gpu` — `wgpu 24` GPU-offloaded Quake renderer for LibreQuake & `mc_q30th_jam`.
//!
//! Includes:
//! - Compute Stage 1 (`cull.wgsl`): Frustum + PVS cluster culling compute pipeline
//! - Compute Stage 2 (`mdl_skin.wgsl`): Alias model morph-frame vertex skinning compute pipeline
//! - BSP2/BSP29 world shader (`world.wgsl`): diffuse + fullbright glow + colored `.lit` lightmaps
//!   + dynamic point lights + dual-layer sky + turbulent liquids + `{` fence alpha
//! - 3D `.mdl` shader (`mdl.wgsl`): monsters, pickups, props, and depth-cleared weapon viewmodel
//! - 2D HUD compositor (`hud.wgsl`): authentic Quake Title Screen, `SBAR`, `CONCHARS` font,
//!   subtitles, dynamic gamepad glyphs, optional CRT scanlines, and telemetry overlay

pub mod splash;
pub use splash::{DownloadItemStatus, DownloadScreenState, SplashRenderer};

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;
use winit::window::Window;

use lq_bsp::{BspMap, SurfaceKind};
use lq_core::{angle_vectors, quake_to_gpu, QualityPreset};
use lq_pak::{MdlModel, QuakePalette, Vfs, Wad2Archive};
use lq_sim::SimSnapshot;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct WorldVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    atlas_rect: [f32; 4],
    lm_uv: [f32; 2],
    kind: f32,
}

impl WorldVertex {
    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<WorldVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute { offset: 0, shader_location: 0, format: wgpu::VertexFormat::Float32x3 },
            wgpu::VertexAttribute { offset: 12, shader_location: 1, format: wgpu::VertexFormat::Float32x2 },
            wgpu::VertexAttribute { offset: 20, shader_location: 2, format: wgpu::VertexFormat::Float32x4 },
            wgpu::VertexAttribute { offset: 36, shader_location: 3, format: wgpu::VertexFormat::Float32x2 },
            wgpu::VertexAttribute { offset: 44, shader_location: 4, format: wgpu::VertexFormat::Float32 },
        ],
    };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct MdlVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    shade: f32,
}

impl MdlVertex {
    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<MdlVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute { offset: 0, shader_location: 0, format: wgpu::VertexFormat::Float32x3 },
            wgpu::VertexAttribute { offset: 12, shader_location: 1, format: wgpu::VertexFormat::Float32x2 },
            wgpu::VertexAttribute { offset: 20, shader_location: 2, format: wgpu::VertexFormat::Float32 },
        ],
    };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct HudVertex {
    ndc: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

impl HudVertex {
    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<HudVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute { offset: 0, shader_location: 0, format: wgpu::VertexFormat::Float32x2 },
            wgpu::VertexAttribute { offset: 8, shader_location: 1, format: wgpu::VertexFormat::Float32x2 },
            wgpu::VertexAttribute { offset: 16, shader_location: 2, format: wgpu::VertexFormat::Float32x4 },
        ],
    };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct DLightGpu {
    pos_radius: [f32; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct WorldUniform {
    view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    params: [f32; 4],
    brush_offset: [f32; 4],
    dlights: [DLightGpu; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct MdlUniform {
    mvp: [[f32; 4]; 4],
    light_rgb: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct AdapterInfo {
    pub name: String,
    pub backend: String,
    pub preset: QualityPreset,
    pub max_tex_dim: u32,
}

#[derive(Clone, Debug, Default)]
pub struct TitleScreenState {
    pub active: bool,
    pub attract_mode: bool,
    pub attract_map: String,
    pub in_map_select: bool,
    pub selected_index: usize,
    pub selected_map_index: usize,
    pub skill: u8,
    pub anim_tic: u64,
    pub pack_name: String,
    pub pack_tabs: Vec<String>,
    pub selected_pack_index: usize,
    pub map_list: Vec<String>,
    pub map_has_lit: Vec<bool>,
    pub preset_label: String,
}

#[derive(Clone, Debug, Default)]
pub struct OverlayState {
    pub show_telemetry: bool,
    pub show_subtitles: bool,
    pub show_pause: bool,
    pub crt_enabled: bool,
    pub overbright: bool,
    pub fov_deg: f32,
    pub fps: f32,
    pub frame_ms: f32,
    pub sim_tps: f32,
    pub controller_prompt: Option<String>,
    pub title: Option<TitleScreenState>,
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    w: u32,
    h: u32,
}

struct ShelfAtlas {
    size: u32,
    rgba: Vec<u8>,
    cx: u32,
    cy: u32,
    rh: u32,
}

impl ShelfAtlas {
    fn new(size: u32, fill: u8) -> Self {
        Self {
            size,
            rgba: vec![fill; (size * size * 4) as usize],
            cx: 1,
            cy: 1,
            rh: 0,
        }
    }

    fn insert(&mut self, w: u32, h: u32, src: &[u8]) -> Option<Rect> {
        if w == 0 || h == 0 || w + 2 > self.size || h + 2 > self.size {
            return None;
        }
        if self.cx + w + 2 > self.size {
            self.cx = 1;
            self.cy += self.rh + 2;
            self.rh = 0;
        }
        if self.cy + h + 2 > self.size {
            return None;
        }
        let ox = self.cx;
        let oy = self.cy;
        let stride = self.size as usize * 4;
        for y in 0..h {
            let s0 = (y * w * 4) as usize;
            let s1 = s0 + (w * 4) as usize;
            let d0 = (oy + y) as usize * stride + (ox * 4) as usize;
            if s1 <= src.len() && d0 + (w * 4) as usize <= self.rgba.len() {
                self.rgba[d0..d0 + (w * 4) as usize].copy_from_slice(&src[s0..s1]);
            }
        }
        self.cx += w + 2;
        self.rh = self.rh.max(h);
        let inv = 1.0 / self.size as f32;
        Some(Rect {
            u0: (ox as f32 + 0.5) * inv,
            v0: (oy as f32 + 0.5) * inv,
            u1: (ox as f32 + w as f32 - 0.5) * inv,
            v1: (oy as f32 + h as f32 - 0.5) * inv,
            w,
            h,
        })
    }
}

const MAX_MDL_INSTANCES: u32 = 512;
const MAX_WORLD_SLOTS: u32 = 128;

struct GpuBrushSlice {
    model_index: usize,
    first_vert: u32,
    vert_count: u32,
}

struct GpuMdl {
    skin_bg: wgpu::BindGroup,
    vbuf: wgpu::Buffer,
    verts_per_frame: u32,
    frame_count: u32,
}

pub struct GpuRenderer {
    _instance: wgpu::Instance,
    surface: Option<wgpu::Surface<'static>>,
    surface_cfg: Option<wgpu::SurfaceConfiguration>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    _format: wgpu::TextureFormat,
    pub info: AdapterInfo,
    pub width: u32,
    pub height: u32,

    // Compute pipelines (GPU offloading stages 1 & 2)
    pub cull_pipeline: wgpu::ComputePipeline,
    pub skin_pipeline: wgpu::ComputePipeline,

    // World pipeline & buffers
    world_pipeline: wgpu::RenderPipeline,
    world_bg: wgpu::BindGroup,
    world_uniform_buf: wgpu::Buffer,
    world_uniform_stride: u32,
    world_vbuf: wgpu::Buffer,
    world_static_vert_count: u32,
    brush_slices: Vec<GpuBrushSlice>,
    depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,

    // MDL pipeline & cache
    mdl_pipeline: wgpu::RenderPipeline,
    mdl_bgl: wgpu::BindGroupLayout,
    mdl_uniform_buf: wgpu::Buffer,
    mdl_uniform_stride: u32,
    mdl_samp: wgpu::Sampler,
    mdl_cache: HashMap<String, Option<GpuMdl>>,

    // HUD pipeline & atlas
    hud_pipeline: wgpu::RenderPipeline,
    hud_bg: wgpu::BindGroup,
    hud_vbuf: wgpu::Buffer,
    hud_capacity: usize,
    hud_verts: Vec<HudVertex>,
    hud_rects: HashMap<String, Rect>,
    conchars_rect: Option<Rect>,
    white_rect: Rect,

    // Assets retained for map reloads / lazy MDL uploads
    palette: QuakePalette,
    pub vfs_loaded_models: usize,
    offscreen_tex: Option<wgpu::Texture>,
    offscreen_view: Option<wgpu::TextureView>,
    has_lit: bool,
    pub map_face_count: usize,
    title_cam: Option<([f32; 3], f32, f32)>,
}

impl GpuRenderer {
    pub fn new_windowed(
        window: Arc<Window>,
        map: &BspMap,
        vfs: &Vfs,
        preset_override: Option<QualityPreset>,
        vsync: bool,
    ) -> Result<Self> {
        let size = window.inner_size();
        let w = size.width.max(320);
        let h = size.height.max(200);
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let surface = instance.create_surface(window).context("create surface")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .context("request adapter")?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(caps.formats[0]);
        let cfg = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: w,
            height: h,
            present_mode: if vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync },
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        let r = Self::build_core(instance, adapter, Some(surface), Some(cfg), w, h, format, map, vfs, preset_override)?;
        if let (Some(s), Some(c)) = (r.surface.as_ref(), r.surface_cfg.as_ref()) {
            s.configure(&r.device, c);
        }
        Ok(r)
    }

    pub fn new_headless(
        w: u32,
        h: u32,
        map: &BspMap,
        vfs: &Vfs,
        preset_override: Option<QualityPreset>,
    ) -> Result<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .context("request headless adapter")?;
        Self::build_core(instance, adapter, None, None, w, h, wgpu::TextureFormat::Rgba8UnormSrgb, map, vfs, preset_override)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_core(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        surface: Option<wgpu::Surface<'static>>,
        surface_cfg: Option<wgpu::SurfaceConfiguration>,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        map: &BspMap,
        vfs: &Vfs,
        preset_override: Option<QualityPreset>,
    ) -> Result<Self> {
        let ai = adapter.get_info();
        let lower = ai.name.to_ascii_lowercase();
        let is_low = lower.contains("v3d") || lower.contains("videocore") || lower.contains("broadcom") || ai.device_type == wgpu::DeviceType::Cpu;
        let preset = preset_override.unwrap_or(if is_low { QualityPreset::PiLow } else { QualityPreset::ClassicPlus });
        let max_tex_dim = adapter.limits().max_texture_dimension_2d.min(4096);
        let info = AdapterInfo {
            name: ai.name,
            backend: format!("{:?}", ai.backend),
            preset,
            max_tex_dim,
        };
        tracing::info!("GPU: {} ({}) | preset={} | max_tex={}", info.name, info.backend, info.preset.label(), max_tex_dim);

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("librequake-rs device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))?;

        let palette = vfs
            .read("gfx/palette.lmp")
            .and_then(|b| QuakePalette::parse(&b))
            .unwrap_or_default();

        // Compute pipeline 1: frustum/PVS cluster culling
        let cull_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cull.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/cull.wgsl").into()),
        });
        let cull_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cull_pipeline"),
            layout: None,
            module: &cull_mod,
            entry_point: Some("cs_cull_clusters"),
            compilation_options: Default::default(),
            cache: None,
        });

        // Compute pipeline 2: MDL morph-frame vertex skinning
        let skin_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mdl_skin.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/mdl_skin.wgsl").into()),
        });
        let skin_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("skin_pipeline"),
            layout: None,
            module: &skin_mod,
            entry_point: Some("cs_skin_mdl"),
            compilation_options: Default::default(),
            cache: None,
        });

        let nearest_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let linear_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // World shader & bind group layout
        let w_align = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let w_size = std::mem::size_of::<WorldUniform>() as u32;
        let world_uniform_stride = w_size.div_ceil(w_align) * w_align;
        let world_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<WorldUniform>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let world_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world_uniform"),
            size: (MAX_WORLD_SLOTS * world_uniform_stride) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (world_verts, world_static_vert_count, brush_slices, world_bg, has_lit) =
            build_world_gpu_resources(&device, &queue, &world_bgl, &world_uniform_buf, &nearest_samp, &linear_samp, map, &palette, max_tex_dim);
        let world_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("world_vbuf"),
            contents: if world_verts.is_empty() { &[0u8; 48] } else { bytemuck::cast_slice(&world_verts) },
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });

        let world_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/world.wgsl").into()),
        });
        let world_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world_pl"),
            bind_group_layouts: &[&world_bgl],
            push_constant_ranges: &[],
        });
        let world_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("world_pipeline"),
            layout: Some(&world_pl),
            vertex: wgpu::VertexState {
                module: &world_mod,
                entry_point: Some("vs_main"),
                buffers: &[WorldVertex::LAYOUT],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &world_mod,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let (depth_tex, depth_view) = create_depth(&device, width, height);

        // MDL pipeline
        let mdl_uniform_stride = device.limits().min_uniform_buffer_offset_alignment.max(256);
        let mdl_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mdl_uniform_buf"),
            size: (MAX_MDL_INSTANCES * mdl_uniform_stride) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mdl_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mdl_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<MdlUniform>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let mdl_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mdl.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/mdl.wgsl").into()),
        });
        let mdl_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mdl_pl"),
            bind_group_layouts: &[&mdl_bgl],
            push_constant_ranges: &[],
        });
        let mdl_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mdl_pipeline"),
            layout: Some(&mdl_pl),
            vertex: wgpu::VertexState {
                module: &mdl_mod,
                entry_point: Some("vs_main"),
                buffers: &[MdlVertex::LAYOUT],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &mdl_mod,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // HUD atlas from gfx.wad + standalone menu LMPs
        let mut hud_atlas = ShelfAtlas::new(1024, 0);
        let white_rect = hud_atlas.insert(4, 4, &[255u8; 4 * 4 * 4]).unwrap();
        let mut hud_rects = HashMap::new();
        let mut conchars_rect = None;

        if let Some(wad_bytes) = vfs.read("gfx.wad") {
            if let Some(wad) = Wad2Archive::parse(&wad_bytes) {
                if let Some(cc) = wad.get_pic("conchars") {
                    let rgba = cc.conchars_to_rgba_white(&palette);
                    conchars_rect = hud_atlas.insert(cc.width, cc.height, &rgba);
                }
                for name in [
                    "sbar", "ibar", "face1", "face2", "face3", "face4", "face5",
                    "num_0", "num_1", "num_2", "num_3", "num_4", "num_5", "num_6", "num_7", "num_8", "num_9",
                    "anum_0", "anum_1", "anum_2", "anum_3", "anum_4", "anum_5", "anum_6", "anum_7", "anum_8", "anum_9",
                    "sb_armor1", "sb_armor2", "sb_armor3", "sb_shells", "sb_nails", "sb_rocket", "sb_cells",
                    "sb_key1", "sb_key2", "disc",
                ] {
                    if let Some(pic) = wad.get_pic(name) {
                        if let Some(r) = hud_atlas.insert(pic.width, pic.height, &pic.to_rgba(&palette)) {
                            hud_rects.insert(name.to_string(), r);
                        }
                    }
                }
            }
        }
        for lmp in [
            "gfx/qplaque.lmp", "gfx/ttl_main.lmp", "gfx/mainmenu.lmp",
            "gfx/menudot1.lmp", "gfx/menudot2.lmp", "gfx/menudot3.lmp",
            "gfx/menudot4.lmp", "gfx/menudot5.lmp", "gfx/menudot6.lmp",
            "gfx/p_option.lmp", "gfx/p_load.lmp", "gfx/p_multi.lmp",
        ] {
            if let Some(bytes) = vfs.read(lmp) {
                if let Some(pic) = lq_pak::PicLump::parse_qpic(&bytes) {
                    if let Some(r) = hud_atlas.insert(pic.width, pic.height, &pic.to_rgba(&palette)) {
                        hud_rects.insert(lmp.to_string(), r);
                    }
                }
            }
        }

        let hud_tex = upload_rgba(&device, &queue, "hud_atlas", hud_atlas.size, hud_atlas.size, &hud_atlas.rgba, wgpu::TextureFormat::Rgba8UnormSrgb);
        let hud_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let hud_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hud_bg"),
            layout: &hud_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&hud_tex.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&nearest_samp) },
            ],
        });
        let hud_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hud.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/hud.wgsl").into()),
        });
        let hud_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud_pl"),
            bind_group_layouts: &[&hud_bgl],
            push_constant_ranges: &[],
        });
        let hud_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud_pipeline"),
            layout: Some(&hud_pl),
            vertex: wgpu::VertexState { module: &hud_mod, entry_point: Some("vs_main"), buffers: &[HudVertex::LAYOUT], compilation_options: Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &hud_mod,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let hud_capacity = 16384 * 6;
        let hud_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud_vbuf"),
            size: (hud_capacity * std::mem::size_of::<HudVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let (offscreen_tex, offscreen_view) = if surface.is_none() {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("offscreen_rt"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            (Some(t), Some(v))
        } else {
            (None, None)
        };

        Ok(Self {
            _instance: instance,
            surface,
            surface_cfg,
            device,
            queue,
            _format: format,
            info,
            width,
            height,
            cull_pipeline,
            skin_pipeline,
            world_pipeline,
            world_bg,
            world_uniform_buf,
            world_uniform_stride,
            world_vbuf,
            world_static_vert_count,
            brush_slices,
            depth_tex,
            depth_view,
            mdl_pipeline,
            mdl_bgl,
            mdl_uniform_buf,
            mdl_uniform_stride,
            mdl_samp: nearest_samp,
            mdl_cache: HashMap::new(),
            hud_pipeline,
            hud_bg,
            hud_vbuf,
            hud_capacity,
            hud_verts: Vec::with_capacity(4096),
            hud_rects,
            conchars_rect,
            white_rect,
            palette,
            vfs_loaded_models: 0,
            offscreen_tex,
            offscreen_view,
            has_lit,
            map_face_count: map.faces.len(),
            title_cam: find_intermission_cam(map),
        })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 { return; }
        self.width = w;
        self.height = h;
        if let (Some(s), Some(c)) = (self.surface.as_ref(), self.surface_cfg.as_mut()) {
            c.width = w;
            c.height = h;
            s.configure(&self.device, c);
        }
        let (dt, dv) = create_depth(&self.device, w, h);
        self.depth_tex = dt;
        self.depth_view = dv;
    }

    pub fn preload_mdl(&mut self, vfs: &Vfs, path: &str) {
        if self.mdl_cache.contains_key(path) {
            return;
        }
        let loaded = vfs.read(path).and_then(|b| MdlModel::parse(&b, &self.palette)).map(|model| {
            let skin_tex = upload_rgba(&self.device, &self.queue, path, model.skin_width, model.skin_height, &model.skin_rgba, wgpu::TextureFormat::Rgba8UnormSrgb);
            let skin_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mdl_bg"),
                layout: &self.mdl_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.mdl_uniform_buf,
                            offset: 0,
                            size: std::num::NonZeroU64::new(std::mem::size_of::<MdlUniform>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&skin_tex.create_view(&Default::default())) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.mdl_samp) },
                ],
            });
            let frame_count = model.frames.len().max(1);
            let verts_per_frame = (model.triangles.len() * 3).max(3);
            let mut all_verts = Vec::with_capacity(frame_count * verts_per_frame);
            for fi in 0..frame_count {
                let mut fv = build_mdl_frame_verts(&model, fi as u32);
                fv.truncate(verts_per_frame);
                while fv.len() < verts_per_frame {
                    fv.push(MdlVertex { pos: [0.0; 3], uv: [0.0; 2], shade: 1.0 });
                }
                all_verts.extend_from_slice(&fv);
            }
            let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mdl_vbuf"),
                contents: bytemuck::cast_slice(&all_verts),
                usage: wgpu::BufferUsages::VERTEX,
            });
            self.vfs_loaded_models += 1;
            GpuMdl {
                skin_bg,
                vbuf,
                verts_per_frame: verts_per_frame as u32,
                frame_count: frame_count as u32,
            }
        });
        self.mdl_cache.insert(path.to_string(), loaded);
    }

    pub fn reload_map(&mut self, map: &BspMap) {
        let nearest_samp = self.device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Nearest, min_filter: wgpu::FilterMode::Nearest, ..Default::default() });
        let linear_samp = self.device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let world_bgl = self.world_pipeline.get_bind_group_layout(0);
        let (verts, static_vert_count, brush_slices, bg, has_lit) = build_world_gpu_resources(&self.device, &self.queue, &world_bgl, &self.world_uniform_buf, &nearest_samp, &linear_samp, map, &self.palette, self.info.max_tex_dim);
        self.world_static_vert_count = static_vert_count;
        self.brush_slices = brush_slices;
        self.world_vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("world_vbuf"),
            contents: if verts.is_empty() { &[0u8; 48] } else { bytemuck::cast_slice(&verts) },
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        self.world_bg = bg;
        self.has_lit = has_lit;
        self.map_face_count = map.faces.len();
        self.title_cam = find_intermission_cam(map);
    }

    pub fn render_window(&mut self, vfs: &Vfs, snap: &SimSnapshot, alpha: f32, overlay: &OverlayState) -> Result<()> {
        let surface = self.surface.as_ref().context("not windowed")?;
        let frame = match surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                if let Some(c) = self.surface_cfg.as_ref() {
                    surface.configure(&self.device, c);
                }
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let view = frame.texture.create_view(&Default::default());
        self.encode_frame(&view, vfs, snap, alpha, overlay);
        frame.present();
        Ok(())
    }

    pub fn render_to_rgba(&mut self, vfs: &Vfs, snap: &SimSnapshot, alpha: f32, overlay: &OverlayState) -> Result<Vec<u8>> {
        let view = self.offscreen_view.clone().context("not headless")?;
        let tex = self.offscreen_tex.clone().context("not headless")?;
        self.encode_frame(&view, vfs, snap, alpha, overlay);

        let unpadded = self.width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = unpadded.div_ceil(align) * align;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded * self.height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &readback, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(self.height) } },
            wgpu::Extent3d { width: self.width, height: self.height, depth_or_array_layers: 1 },
        );
        self.queue.submit(Some(enc.finish()));
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()??;
        let mapped = slice.get_mapped_range();
        let mut out = Vec::with_capacity((unpadded * self.height) as usize);
        for y in 0..self.height {
            let s = (y * padded) as usize;
            out.extend_from_slice(&mapped[s..s + unpadded as usize]);
        }
        drop(mapped);
        readback.unmap();
        Ok(out)
    }

    fn encode_frame(&mut self, target_view: &wgpu::TextureView, vfs: &Vfs, snap: &SimSnapshot, alpha: f32, overlay: &OverlayState) {
        // Preload weapon & visible entity MDLs lazily.
        self.preload_mdl(vfs, &snap.weapon_model);
        for e in &snap.entities {
            self.preload_mdl(vfs, &e.model_path);
        }

        let in_title_menu = overlay.title.as_ref().is_some_and(|t| t.active && !t.attract_mode);
        let (mut eye_q, mut yaw_deg, mut pitch_deg, mut roll_deg) = snap.interpolated_camera(alpha);
        if in_title_menu {
            roll_deg = 0.0;
            if let Some(title) = overlay.title.as_ref() {
                // Subtle live cinematic camera pan while on Title Screen menu!
                if let Some((cam_pos, cam_pitch, cam_yaw)) = self.title_cam {
                    eye_q = cam_pos;
                    yaw_deg = cam_yaw + (title.anim_tic as f32 * 0.18).sin() * 14.0;
                    pitch_deg = cam_pitch;
                } else {
                    yaw_deg += (title.anim_tic as f32 * 0.18).sin() * 14.0;
                    pitch_deg = -4.0;
                }
            }
        }
        let eye_g = Vec3::from(quake_to_gpu(eye_q));
        let (fwd_q, _, up_q) = angle_vectors(pitch_deg, yaw_deg, roll_deg);
        let fwd_g = Vec3::from(quake_to_gpu(fwd_q.to_array())).normalize();
        let up_g = Vec3::from(quake_to_gpu(up_q.to_array())).normalize();
        let fov = if overlay.fov_deg > 40.0 { overlay.fov_deg } else { 90.0 };
        let aspect = self.width as f32 / self.height.max(1) as f32;
        let proj = Mat4::perspective_rh((fov * 0.72).to_radians(), aspect, 1.5, 8192.0);
        let view_mat = Mat4::look_at_rh(eye_g, eye_g + fwd_g, up_g);
        let view_proj = proj * view_mat;

        let mut dlights = [DLightGpu { pos_radius: [0.0; 4], color: [0.0; 4] }; 8];
        let dl_count = snap.dlights.len().min(8);
        for (i, dl) in snap.dlights.iter().take(8).enumerate() {
            let gp = quake_to_gpu(dl.pos);
            dlights[i] = DLightGpu {
                pos_radius: [gp[0], gp[1], gp[2], dl.radius],
                color: [dl.color[0], dl.color[1], dl.color[2], 1.0],
            };
        }
        // Stage world uniform slot 0 (static world) + slots 1..MAX_WORLD_SLOTS for active moving doors/plats.
        let w_stride = self.world_uniform_stride as usize;
        let mut active_brush_slots: HashMap<usize, u32> = HashMap::new();
        let moved_count = snap.brush_offsets.len().min((MAX_WORLD_SLOTS - 1) as usize);
        let mut world_staging = vec![0u8; (1 + moved_count) * w_stride];
        let base_uniform = WorldUniform {
            view_proj: view_proj.to_cols_array_2d(),
            cam_pos: [eye_g.x, eye_g.y, eye_g.z, snap.time_sec],
            params: [
                if overlay.overbright { 1.0 } else { 0.0 },
                dl_count as f32,
                if snap.in_water { 1.0 } else { 0.0 },
                if overlay.crt_enabled { 1.0 } else { 0.0 },
            ],
            brush_offset: [0.0; 4],
            dlights,
        };
        let b_bytes = bytemuck::bytes_of(&base_uniform);
        world_staging[..b_bytes.len()].copy_from_slice(b_bytes);
        for (i, &(m_idx, off_q)) in snap.brush_offsets.iter().take(moved_count).enumerate() {
            let slot = (i + 1) as u32;
            let go = quake_to_gpu(off_q);
            let mut u = base_uniform;
            u.brush_offset = [go[0], go[1], go[2], 0.0];
            let ub = bytemuck::bytes_of(&u);
            let dst = (slot as usize) * w_stride;
            world_staging[dst..dst + ub.len()].copy_from_slice(ub);
            active_brush_slots.insert(m_idx, slot);
        }
        self.queue.write_buffer(&self.world_uniform_buf, 0, &world_staging);

        // Stage all MDL instance uniforms into a single dynamic-offset buffer BEFORE encoding draw calls!
        let stride = self.mdl_uniform_stride as usize;
        let mut staged_ents: Vec<(u32, usize)> = Vec::new();
        let mut staging: Vec<u8> = Vec::new();
        let mut vm_ready = false;

        if !in_title_menu {
            let mut candidates: Vec<(f32, usize)> = snap
                .entities
                .iter()
                .enumerate()
                .filter(|(_, e)| matches!(self.mdl_cache.get(&e.model_path), Some(Some(_))))
                .map(|(idx, e)| {
                    let dx = e.origin[0] - eye_q[0];
                    let dy = e.origin[1] - eye_q[1];
                    let dz = e.origin[2] - eye_q[2];
                    (dx * dx + dy * dy + dz * dz, idx)
                })
                .collect();
            candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
            candidates.truncate((MAX_MDL_INSTANCES - 1) as usize);

            let total_slots = 1 + candidates.len();
            staging.resize(total_slots * stride, 0);

            // Slot 0: first-person weapon viewmodel (drops away when dead).
            if (!snap.dead || snap.death_tics < 20)
                && matches!(self.mdl_cache.get(&snap.weapon_model), Some(Some(_)))
            {
                let vm_proj = Mat4::perspective_rh(65.0f32.to_radians(), aspect, 1.0, 256.0);
                let bob_y = snap.bob_offset * 0.25 + 1.1;
                let drop = if snap.dead { (snap.death_tics as f32 / 20.0) * 16.0 } else { 0.0 };
                let vm_model = Mat4::from_translation(Vec3::new(0.0, bob_y - drop, -2.5))
                    * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
                let mvp = vm_proj * vm_model;
                let glow = 1.0 + snap.muzzle_flash * 0.7;
                let u = MdlUniform { mvp: mvp.to_cols_array_2d(), light_rgb: [glow, glow * 0.95, glow * 0.88, 1.0] };
                let bytes = bytemuck::bytes_of(&u);
                staging[..bytes.len()].copy_from_slice(bytes);
                vm_ready = true;
            }

            // Slots 1..MAX_MDL_INSTANCES: closest world entities (monsters, pickups, torches, projectiles).
            for (i, (_, ent_idx)) in candidates.into_iter().enumerate() {
                let slot = (i + 1) as u32;
                let ent = &snap.entities[ent_idx];
                let gp = Vec3::from(quake_to_gpu(ent.origin));
                let model_mat = Mat4::from_translation(gp) * Mat4::from_rotation_y(ent.yaw_deg.to_radians());
                let mvp = view_proj * model_mat;
                let u = MdlUniform {
                    mvp: mvp.to_cols_array_2d(),
                    light_rgb: [
                        ent.light[0].max(0.35),
                        ent.light[1].max(0.35),
                        ent.light[2].max(0.35),
                        1.0,
                    ],
                };
                let bytes = bytemuck::bytes_of(&u);
                let off = (slot as usize) * stride;
                staging[off..off + bytes.len()].copy_from_slice(bytes);
                staged_ents.push((slot, ent_idx));
            }

            self.queue.write_buffer(&self.mdl_uniform_buf, 0, &staging);
        }

        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("lq_frame") });

        // Pass 1: World BSP2 + .lit lightmap + Sky + Liquids + multi-instance MDLs
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.04, g: 0.03, b: 0.05, a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            if self.world_static_vert_count > 0 || !self.brush_slices.is_empty() {
                rp.set_pipeline(&self.world_pipeline);
                rp.set_vertex_buffer(0, self.world_vbuf.slice(..));
                if self.world_static_vert_count > 0 {
                    rp.set_bind_group(0, &self.world_bg, &[0]);
                    rp.draw(0..self.world_static_vert_count, 0..1);
                }
                for sl in &self.brush_slices {
                    if sl.vert_count == 0 {
                        continue;
                    }
                    let slot = active_brush_slots.get(&sl.model_index).copied().unwrap_or(0);
                    rp.set_bind_group(0, &self.world_bg, &[slot * self.world_uniform_stride]);
                    rp.draw(sl.first_vert..sl.first_vert + sl.vert_count, 0..1);
                }
            }

            if !staged_ents.is_empty() {
                rp.set_pipeline(&self.mdl_pipeline);
                for (slot, ent_idx) in &staged_ents {
                    let ent = &snap.entities[*ent_idx];
                    if let Some(Some(gm)) = self.mdl_cache.get(&ent.model_path) {
                        let fi = ent.frame % gm.frame_count.max(1);
                        let v0 = fi * gm.verts_per_frame;
                        rp.set_bind_group(0, &gm.skin_bg, &[(*slot) * self.mdl_uniform_stride]);
                        rp.set_vertex_buffer(0, gm.vbuf.slice(..));
                        rp.draw(v0..v0 + gm.verts_per_frame, 0..1);
                    }
                }
            }
        }

        // Pass 2: First-person weapon viewmodel (depth cleared so it never clips into walls!)
        if vm_ready {
            if let Some(Some(wm)) = self.mdl_cache.get(&snap.weapon_model) {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("viewmodel_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target_view,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth_view,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    occlusion_query_set: None,
                    timestamp_writes: None,
                });
                let fi = snap.weapon_frame % wm.frame_count.max(1);
                let v0 = fi * wm.verts_per_frame;
                rp.set_pipeline(&self.mdl_pipeline);
                rp.set_bind_group(0, &wm.skin_bg, &[0]);
                rp.set_vertex_buffer(0, wm.vbuf.slice(..));
                rp.draw(v0..v0 + wm.verts_per_frame, 0..1);
            }
        }

        // Pass 3: 2D HUD / Title Screen / SBAR / Subtitles / Telemetry / CRT scanlines
        self.build_hud(snap, overlay);
        if !self.hud_verts.is_empty() {
            let count = self.hud_verts.len().min(self.hud_capacity);
            self.queue.write_buffer(&self.hud_vbuf, 0, bytemuck::cast_slice(&self.hud_verts[..count]));
            let mut hp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            hp.set_pipeline(&self.hud_pipeline);
            hp.set_bind_group(0, &self.hud_bg, &[]);
            hp.set_vertex_buffer(0, self.hud_vbuf.slice(..));
            hp.draw(0..count as u32, 0..1);
        }

        self.queue.submit(Some(enc.finish()));
    }

    fn push_quad(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: Rect, color: [f32; 4]) {
        if self.hud_verts.len() + 6 > self.hud_capacity { return; }
        let w = self.width as f32;
        let h = self.height as f32;
        let nx0 = (x0 / w) * 2.0 - 1.0;
        let ny0 = 1.0 - (y0 / h) * 2.0;
        let nx1 = (x1 / w) * 2.0 - 1.0;
        let ny1 = 1.0 - (y1 / h) * 2.0;
        self.hud_verts.push(HudVertex { ndc: [nx0, ny0], uv: [r.u0, r.v0], color });
        self.hud_verts.push(HudVertex { ndc: [nx1, ny0], uv: [r.u1, r.v0], color });
        self.hud_verts.push(HudVertex { ndc: [nx1, ny1], uv: [r.u1, r.v1], color });
        self.hud_verts.push(HudVertex { ndc: [nx0, ny0], uv: [r.u0, r.v0], color });
        self.hud_verts.push(HudVertex { ndc: [nx1, ny1], uv: [r.u1, r.v1], color });
        self.hud_verts.push(HudVertex { ndc: [nx0, ny1], uv: [r.u0, r.v1], color });
    }

    fn draw_text(&mut self, text: &str, mut x: f32, y: f32, size: f32, color: [f32; 4]) {
        let Some(cc) = self.conchars_rect else { return; };
        let du = (cc.u1 - cc.u0) / 16.0;
        let dv = (cc.v1 - cc.v0) / 16.0;
        for b in text.bytes() {
            let idx = b as usize;
            if b == b' ' {
                x += size;
                continue;
            }
            let col = (idx % 16) as f32;
            let row = (idx / 16) as f32;
            let r = Rect {
                u0: cc.u0 + col * du,
                v0: cc.v0 + row * dv,
                u1: cc.u0 + (col + 1.0) * du,
                v1: cc.v0 + (row + 1.0) * dv,
                w: 8,
                h: 8,
            };
            self.push_quad(x, y, x + size, y + size, r, color);
            x += size;
        }
    }

    fn draw_sbar_num(&mut self, val: i32, right_x: f32, y: f32, scale: f32, alt: bool) {
        let s = val.clamp(0, 999).to_string();
        let prefix = if alt { "anum_" } else { "num_" };
        let mut x = right_x;
        for ch in s.chars().rev() {
            let key = format!("{prefix}{ch}");
            if let Some(&r) = self.hud_rects.get(&key) {
                x -= r.w as f32 * scale;
                self.push_quad(x, y, x + r.w as f32 * scale, y + r.h as f32 * scale, r, [1.0; 4]);
            }
        }
    }

    fn build_hud(&mut self, snap: &SimSnapshot, overlay: &OverlayState) {
        self.hud_verts.clear();
        let w = self.width as f32;
        let h = self.height as f32;
        let white = self.white_rect;

        // Damage / bonus screen flash tint.
        if snap.damage_flash > 0.04 {
            self.push_quad(0.0, 0.0, w, h, white, [0.85, 0.05, 0.05, snap.damage_flash * 0.45]);
        } else if snap.bonus_flash > 0.04 {
            self.push_quad(0.0, 0.0, w, h, white, [0.95, 0.80, 0.25, snap.bonus_flash * 0.22]);
        }

        // Optional lightweight CRT scanline overlay.
        if overlay.crt_enabled {
            let mut y = 0.0;
            while y < h {
                self.push_quad(0.0, y, w, y + 1.5, white, [0.0, 0.0, 0.0, 0.24]);
                y += 4.0;
            }
        }

        // Attract Mode & Title Screen overlays over live 3D world!
        if let Some(title) = overlay.title.as_ref().filter(|t| t.active) {
            let cx = w * 0.5;
            if title.attract_mode {
                // Live Arcade Attract Mode HUD (center viewport left completely clear!)
                self.push_quad(0.0, 0.0, w, 96.0, white, [0.02, 0.015, 0.02, 0.64]);
                let sx = (h / 420.0).clamp(1.0, 2.0);
                if let Some(&ttl) = self.hud_rects.get("gfx/ttl_main.lmp") {
                    let lw = ttl.w as f32 * sx;
                    self.push_quad(cx - lw * 0.5, 6.0, cx + lw * 0.5, 6.0 + ttl.h as f32 * sx, ttl, [1.0; 4]);
                } else {
                    self.draw_text("LIBREQUAKE-RS", cx - 130.0, 22.0, 20.0, [1.0, 0.78, 0.22, 1.0]);
                }
                let pack_hdr = if title.pack_name.is_empty() {
                    "ATTRACT MODE - AI DEMO"
                } else {
                    title.pack_name.as_str()
                };
                let sub = format!(
                    "{}: {}  |  KILLS: {}/{}  HP: {}",
                    pack_hdr,
                    title.attract_map.to_ascii_uppercase(),
                    snap.kills,
                    snap.total_monsters,
                    snap.health
                );
                self.draw_text(&sub, (cx - sub.len() as f32 * 6.5).max(16.0), 74.0, 13.0, [1.0, 0.88, 0.42, 1.0]);

                if let Some(cp) = &overlay.controller_prompt {
                    let py = h - 144.0;
                    self.push_quad(12.0, py - 4.0, w - 12.0, py + 16.0, white, [0.02, 0.03, 0.05, 0.78]);
                    self.draw_text(cp, 20.0, py, 11.0, [0.80, 0.92, 1.0, 1.0]);
                }

                // Bottom arcade difficulty & start bar.
                self.push_quad(0.0, h - 116.0, w, h, white, [0.02, 0.018, 0.025, 0.84]);
                let labels = ["[1] EASY", "[2] NORMAL", "[3] HARD", "[4] NIGHTMARE"];
                let active_bg = [
                    [0.14, 0.48, 0.20, 0.92],
                    [0.55, 0.40, 0.08, 0.92],
                    [0.65, 0.24, 0.06, 0.92],
                    [0.68, 0.08, 0.10, 0.94],
                ];
                let badge_w = 158.0;
                let gap = 16.0;
                let total_w = badge_w * 4.0 + gap * 3.0;
                let x0 = cx - total_w * 0.5;
                let by0 = h - 104.0;
                for (i, label) in labels.iter().enumerate() {
                    let bx0 = x0 + i as f32 * (badge_w + gap);
                    let is_sel = i == title.skill.min(3) as usize;
                    let bg = if is_sel { active_bg[i] } else { [0.10, 0.10, 0.12, 0.72] };
                    let fg = if is_sel { [1.0, 0.98, 0.88, 1.0] } else { [0.72, 0.70, 0.68, 1.0] };
                    self.push_quad(bx0, by0, bx0 + badge_w, by0 + 28.0, white, bg);
                    let tx = bx0 + (badge_w - label.len() as f32 * 11.0) * 0.5;
                    self.draw_text(label, tx, by0 + 8.0, 11.0, fg);
                }

                if (title.anim_tic / 32) % 2 == 0 {
                    let cta = format!("PRESS ENTER / START TO PLAY  [{}]", lq_core::skill_name(title.skill));
                    self.draw_text(&cta, (cx - cta.len() as f32 * 7.0).max(16.0), h - 62.0, 14.0, [1.0, 0.94, 0.45, 1.0]);
                }
                let hint = "[1-4] DIFFICULTY   [ENTER/A] PLAY   [M] CHOOSE MAP   [ESC] MENU   [N] NEXT DEMO";
                self.draw_text(hint, (cx - hint.len() as f32 * 5.5).max(16.0), h - 24.0, 11.0, [0.82, 0.90, 0.98, 1.0]);
                return;
            }

            // Title Screen Menu & Multi-Pack Choose Map Browser over live panning world!
            self.push_quad(0.0, 0.0, w, h, white, [0.03, 0.02, 0.025, 0.44]);
            let sx = h / 240.0;
            let pack_title = if title.pack_name.is_empty() {
                "QUAKE MIRRORED V1.1"
            } else {
                title.pack_name.as_str()
            };

            if !title.in_map_select {
                if let Some(&pl) = self.hud_rects.get("gfx/qplaque.lmp") {
                    self.push_quad(cx - 140.0 * sx, 22.0 * sx, cx - 140.0 * sx + pl.w as f32 * sx, 22.0 * sx + pl.h as f32 * sx, pl, [1.0; 4]);
                }
                if let Some(&ttl) = self.hud_rects.get("gfx/ttl_main.lmp") {
                    let lw = ttl.w as f32 * sx;
                    self.push_quad(cx - lw * 0.5, 18.0 * sx, cx + lw * 0.5, 18.0 * sx + ttl.h as f32 * sx, ttl, [1.0; 4]);
                } else {
                    self.draw_text("LIBREQUAKE-RS", cx - 140.0, 42.0, 22.0, [1.0, 0.78, 0.22, 1.0]);
                }
                self.draw_text(pack_title, cx - pack_title.len() as f32 * 7.5, 130.0, 15.0, [0.95, 0.85, 0.55, 1.0]);

                let menu_bg_y = 176.0;
                let card_bot = 492.0f32.min(h - 54.0);
                self.push_quad(cx - 295.0, menu_bg_y - 22.0, cx + 295.0, card_bot, white, [0.02, 0.015, 0.018, 0.86]);
                self.push_quad(cx - 295.0, menu_bg_y - 22.0, cx + 295.0, menu_bg_y - 19.0, white, [0.85, 0.62, 0.16, 0.92]);
                self.push_quad(cx - 295.0, card_bot - 3.0, cx + 295.0, card_bot, white, [0.85, 0.62, 0.16, 0.92]);

                let skill_color = match title.skill {
                    0 => [0.45, 0.96, 0.55, 1.0],
                    1 => [1.0, 0.88, 0.40, 1.0],
                    2 => [1.0, 0.58, 0.22, 1.0],
                    _ => [1.0, 0.28, 0.28, 1.0],
                };

                let items = [
                    "PLAY: START HUB".to_string(),
                    format!("CHOOSE MAP ({} MAPS)", title.map_list.len()),
                    format!("MAP PACK: < {pack_title} >"),
                    format!("DIFFICULTY: < {} >", lq_core::skill_name(title.skill)),
                    "WATCH ATTRACT MODE".to_string(),
                    format!("PRESET: {}", title.preset_label.to_ascii_uppercase()),
                    "DOWNLOAD MAP PACKS".to_string(),
                    "QUIT".to_string(),
                ];
                for (i, label) in items.iter().enumerate() {
                    let y = menu_bg_y + i as f32 * 36.0;
                    let col = if i == 3 {
                        skill_color
                    } else if i == title.selected_index {
                        [1.0, 0.92, 0.35, 1.0]
                    } else {
                        [0.85, 0.72, 0.55, 1.0]
                    };
                    if i == title.selected_index {
                        self.draw_text(">", cx - 268.0, y, 15.0, [1.0, 0.45, 0.15, 1.0]);
                    }
                    self.draw_text(label, cx - 244.0, y, 14.0, col);
                }

                if let Some(cp) = &overlay.controller_prompt {
                    self.draw_text(cp, 20.0, 16.0, 12.0, [0.75, 0.92, 1.0, 1.0]);
                }
                self.push_quad(0.0, h - 30.0, w, h, white, [0.02, 0.02, 0.03, 0.85]);
                let help = "[UP/DOWN] SELECT   [LEFT/RIGHT] PACK/SKILL   [ENTER/A] CONFIRM   [M] MAPS   [ESC] ATTRACT";
                self.draw_text(help, (cx - help.len() as f32 * 5.0).max(12.0), h - 21.0, 10.0, [0.92, 0.92, 0.95, 1.0]);
                return;
            }

            // Full Multi-Pack Choose Map Browser
            let skill_color = match title.skill {
                0 => [0.45, 0.96, 0.55, 1.0],
                1 => [1.0, 0.88, 0.40, 1.0],
                2 => [1.0, 0.58, 0.22, 1.0],
                _ => [1.0, 0.28, 0.28, 1.0],
            };
            let hdr_title = "CHOOSE MAP";
            self.draw_text(hdr_title, cx - hdr_title.len() as f32 * 13.0 + 2.0, 44.0, 26.0, [0.0, 0.0, 0.0, 0.9]);
            self.draw_text(hdr_title, cx - hdr_title.len() as f32 * 13.0, 42.0, 26.0, [1.0, 0.82, 0.30, 1.0]);

            let px0 = (cx - 390.0).max(20.0);
            let px1 = (cx + 390.0).min(w - 20.0);
            let py0 = 92.0;
            let py1 = h - 44.0;
            self.push_quad(px0, py0, px1, py1, white, [0.02, 0.018, 0.024, 0.90]);
            self.push_quad(px0, py0, px1, py0 + 3.0, white, [0.90, 0.66, 0.18, 0.95]);
            self.push_quad(px0, py1 - 3.0, px1, py1, white, [0.90, 0.66, 0.18, 0.95]);

            // Pack Tab Strip
            let tab_count = title.pack_tabs.len().max(1);
            let strip_w = px1 - px0 - 28.0;
            let gap = 8.0;
            let tab_w = (strip_w - gap * (tab_count.saturating_sub(1) as f32)) / tab_count as f32;
            let ty0 = py0 + 16.0;
            let ty1 = ty0 + 32.0;
            for (i, tab) in title.pack_tabs.iter().enumerate() {
                let bx0 = px0 + 14.0 + i as f32 * (tab_w + gap);
                let bx1 = bx0 + tab_w;
                let is_sel = i == title.selected_pack_index;
                let bg = if is_sel {
                    [0.78, 0.56, 0.12, 0.95]
                } else {
                    [0.12, 0.12, 0.16, 0.88]
                };
                let fg = if is_sel {
                    [1.0, 0.99, 0.92, 1.0]
                } else {
                    [0.72, 0.72, 0.78, 1.0]
                };
                self.push_quad(bx0, ty0, bx1, ty1, white, bg);
                let max_chars = ((tab_w - 10.0) / 10.5).floor().max(3.0) as usize;
                let label: String = tab.chars().take(max_chars).collect();
                let tx = bx0 + (tab_w - label.len() as f32 * 10.5) * 0.5;
                self.draw_text(&label, tx, ty0 + 10.0, 10.5, fg);
            }

            // Pack info & difficulty row
            let info_y = ty1 + 16.0;
            let total_maps = title.map_list.len();
            let cur_num = if total_maps == 0 { 0 } else { title.selected_map_index + 1 };
            let left_info = format!("{} ({} MAPS)", pack_title, total_maps);
            let right_info = format!(
                "SKILL: {}  [{}/{}]",
                lq_core::skill_name(title.skill),
                cur_num,
                total_maps
            );
            self.draw_text(&left_info, px0 + 20.0, info_y, 12.0, [0.95, 0.86, 0.62, 1.0]);
            self.draw_text(
                &right_info,
                px1 - 20.0 - right_info.len() as f32 * 11.0,
                info_y,
                11.0,
                skill_color,
            );

            // Divider line
            let list_y0 = info_y + 24.0;
            self.push_quad(px0 + 14.0, list_y0 - 6.0, px1 - 14.0, list_y0 - 4.0, white, [0.45, 0.35, 0.16, 0.75]);

            // Scrollable map list (up to 14 rows fitting comfortably at 1280x720)
            let row_h = 30.0;
            let visible_rows = ((py1 - list_y0 - 16.0) / row_h).floor().clamp(6.0, 15.0) as usize;
            let max_scroll = total_maps.saturating_sub(visible_rows);
            let start = title
                .selected_map_index
                .saturating_sub(visible_rows / 2)
                .min(max_scroll);

            for row in 0..visible_rows {
                let idx = start + row;
                let Some(m) = title.map_list.get(idx) else { break; };
                let ry = list_y0 + row as f32 * row_h;
                let is_sel = idx == title.selected_map_index;
                if is_sel {
                    self.push_quad(px0 + 18.0, ry, px1 - 36.0, ry + row_h - 4.0, white, [0.38, 0.27, 0.06, 0.82]);
                    self.draw_text(">", px0 + 28.0, ry + 6.0, 14.0, [1.0, 0.45, 0.15, 1.0]);
                }
                let col = if is_sel {
                    [1.0, 0.94, 0.42, 1.0]
                } else {
                    [0.84, 0.80, 0.72, 1.0]
                };
                let label = format!("{:02}. {}", idx + 1, m.to_ascii_uppercase());
                self.draw_text(&label, px0 + 52.0, ry + 7.0, 13.0, col);

                if title.map_has_lit.get(idx).copied().unwrap_or(false) {
                    let badge_x0 = px1 - 102.0;
                    let badge_y0 = ry + 4.0;
                    self.push_quad(badge_x0, badge_y0, badge_x0 + 52.0, badge_y0 + 18.0, white, [0.10, 0.34, 0.42, 0.92]);
                    self.draw_text("LIT", badge_x0 + 10.0, badge_y0 + 4.0, 10.5, [0.68, 0.96, 1.0, 1.0]);
                }
            }

            // Compact scrollbar when list overflows
            if total_maps > visible_rows {
                let sb_x0 = px1 - 24.0;
                let sb_x1 = px1 - 16.0;
                let sb_y0 = list_y0 + 2.0;
                let sb_h = visible_rows as f32 * row_h - 6.0;
                self.push_quad(sb_x0, sb_y0, sb_x1, sb_y0 + sb_h, white, [0.16, 0.14, 0.18, 0.80]);
                let thumb_h = (sb_h * (visible_rows as f32 / total_maps as f32)).max(24.0);
                let frac = start as f32 / max_scroll.max(1) as f32;
                let ty = sb_y0 + (sb_h - thumb_h) * frac;
                self.push_quad(sb_x0, ty, sb_x1, ty + thumb_h, white, [0.90, 0.68, 0.22, 0.95]);
            }

            if let Some(cp) = &overlay.controller_prompt {
                self.draw_text(cp, 20.0, 16.0, 11.0, [0.75, 0.92, 1.0, 1.0]);
            }
            self.push_quad(0.0, h - 30.0, w, h, white, [0.02, 0.02, 0.03, 0.88]);
            let help = "[LEFT/RIGHT] SWITCH PACK   [UP/DOWN] SELECT MAP   [1-4] SKILL   [ENTER/A] PLAY   [ESC] BACK";
            self.draw_text(help, (cx - help.len() as f32 * 5.0).max(12.0), h - 21.0, 10.0, [0.92, 0.92, 0.95, 1.0]);
            return;
        }

        // Crosshair (hidden while dead).
        let cx = w * 0.5;
        let cy = h * 0.5;
        if !snap.dead {
            self.push_quad(cx - 2.0, cy - 2.0, cx + 2.0, cy + 2.0, white, [1.0, 0.95, 0.8, 0.55]);
        }

        // Classic Quake Status Bar (`SBAR`).
        let s_scale = (h / 240.0).max(1.5).min(3.2);
        let bar_w = 320.0 * s_scale;
        let bar_h = 24.0 * s_scale;
        let bx = (w - bar_w) * 0.5;
        let by = h - bar_h;
        if let Some(&sbar) = self.hud_rects.get("sbar") {
            self.push_quad(bx, by, bx + bar_w, by + bar_h, sbar, [1.0; 4]);
        } else {
            self.push_quad(bx, by, bx + bar_w, by + bar_h, white, [0.16, 0.12, 0.10, 0.92]);
        }
        if let Some(&arm) = self.hud_rects.get(if snap.armor > 150 { "sb_armor3" } else if snap.armor > 75 { "sb_armor2" } else { "sb_armor1" }) {
            self.push_quad(bx + 2.0 * s_scale, by, bx + 26.0 * s_scale, by + 24.0 * s_scale, arm, [1.0; 4]);
        }
        self.draw_sbar_num(snap.armor, bx + 98.0 * s_scale, by, s_scale, snap.armor <= 25);

        let face_idx = ((100 - snap.health.clamp(0, 100)) / 20).clamp(0, 4) + 1;
        if let Some(&face) = self.hud_rects.get(&format!("face{face_idx}")) {
            self.push_quad(bx + 112.0 * s_scale, by, bx + 136.0 * s_scale, by + 24.0 * s_scale, face, [1.0; 4]);
        }
        self.draw_sbar_num(snap.health, bx + 208.0 * s_scale, by, s_scale, snap.health <= 25);

        if let Some(slot) = snap.weapon.ammo_slot() {
            let icon = match slot { 0 => "sb_shells", 1 => "sb_nails", 2 => "sb_rocket", _ => "sb_cells" };
            if let Some(&ic) = self.hud_rects.get(icon) {
                self.push_quad(bx + 224.0 * s_scale, by, bx + 248.0 * s_scale, by + 24.0 * s_scale, ic, [1.0; 4]);
            }
            self.draw_sbar_num(snap.active_ammo.max(0), bx + 316.0 * s_scale, by, s_scale, snap.active_ammo <= 10);
        }

        // Top-left message & map info.
        if let Some(msg) = &snap.message {
            self.draw_text(msg, 18.0, 16.0, 14.0, [1.0, 0.9, 0.35, 1.0]);
        }

        // Accessibility subtitles (shift cleanly above gamepad prompt bar when visible).
        if overlay.show_subtitles && !snap.subtitles.is_empty() {
            let mut sy = if overlay.controller_prompt.is_some() {
                by - 56.0
            } else {
                by - 28.0
            };
            for sub in snap.subtitles.iter().rev().take(2) {
                let sw = sub.len() as f32 * 12.0 + 16.0;
                self.push_quad(cx - sw * 0.5, sy - 4.0, cx + sw * 0.5, sy + 16.0, white, [0.0, 0.0, 0.0, 0.72]);
                self.draw_text(sub, cx - sw * 0.5 + 8.0, sy, 12.0, [1.0, 1.0, 0.92, 1.0]);
                sy -= 24.0;
            }
        }

        // Dynamic gamepad prompt strip.
        if let Some(cp) = &overlay.controller_prompt {
            let py = by - 26.0;
            self.push_quad(12.0, py - 4.0, w - 12.0, py + 16.0, white, [0.02, 0.03, 0.05, 0.78]);
            self.draw_text(cp, 20.0, py, 11.0, [0.80, 0.92, 1.0, 1.0]);
        }

        // Telemetry panel ([F4]).
        if overlay.show_telemetry {
            let pw = 540.0f32.min(w - 20.0);
            let px = w - pw - 14.0;
            let py = 14.0;
            self.push_quad(px, py, px + pw, py + 110.0, white, [0.02, 0.03, 0.05, 0.90]);
            self.draw_text(&format!("FPS: {:5.1} ({:.2} MS)  SIM: {:.0} HZ", overlay.fps, overlay.frame_ms, overlay.sim_tps), px + 14.0, py + 10.0, 11.0, [0.45, 1.0, 0.55, 1.0]);
            let name_s: String = self.info.name.chars().take(24).collect();
            self.draw_text(&format!("GPU: {} ({})", name_s, self.info.backend), px + 14.0, py + 28.0, 11.0, [0.75, 0.9, 1.0, 1.0]);
            self.draw_text(&format!("MAP: {}  FACES: {}  LIT: {}", snap.map_name.to_ascii_uppercase(), self.map_face_count, if self.has_lit { "YES" } else { "NO" }), px + 14.0, py + 46.0, 11.0, [1.0, 0.88, 0.4, 1.0]);
            self.draw_text(&format!("PRESET: {}  SKILL: {}", self.info.preset.label().to_ascii_uppercase(), lq_core::skill_name(snap.skill)), px + 14.0, py + 64.0, 11.0, [0.95, 0.95, 1.0, 1.0]);
            self.draw_text(&format!("K:{}/{}  S:{}/{}  HASH:{:016X}", snap.kills, snap.total_monsters, snap.secrets, snap.total_secrets, snap.state_hash), px + 14.0, py + 82.0, 11.0, [1.0, 0.82, 0.35, 1.0]);
        }

        if snap.dead {
            let t = (snap.death_tics as f32 / 36.0).min(1.0);
            let wash_alpha = 0.25 + 0.25 * t;
            // Deep-crimson blood vignette + screen wash.
            self.push_quad(0.0, 0.0, w, h, white, [0.45, 0.02, 0.02, wash_alpha]);
            let band_h = h * 0.16;
            self.push_quad(0.0, 0.0, w, band_h, white, [0.12, 0.01, 0.01, 0.52]);
            self.push_quad(0.0, by - band_h, w, by, white, [0.12, 0.01, 0.01, 0.52]);

            // Centered modal card.
            let card_x0 = cx - 290.0;
            let card_x1 = cx + 290.0;
            let card_y0 = cy - 125.0;
            let card_y1 = cy + 115.0;
            self.push_quad(card_x0, card_y0, card_x1, card_y1, white, [0.04, 0.01, 0.015, 0.88]);
            self.push_quad(card_x0, card_y0, card_x1, card_y0 + 4.0, white, [0.85, 0.10, 0.10, 0.96]);
            self.push_quad(card_x0, card_y1 - 4.0, card_x1, card_y1, white, [0.85, 0.10, 0.10, 0.96]);

            let title = "YOU DIED";
            let title_x = cx - title.len() as f32 * 18.0;
            let title_y = card_y0 + 30.0;
            self.draw_text(title, title_x + 3.0, title_y + 3.0, 36.0, [0.0, 0.0, 0.0, 0.95]);
            self.draw_text(title, title_x, title_y, 36.0, [1.0, 0.22, 0.18, 1.0]);

            let fallen = format!(
                "FALLEN IN {}  [{}]",
                snap.map_name.to_ascii_uppercase(),
                lq_core::skill_name(snap.skill)
            );
            self.draw_text(&fallen, cx - fallen.len() as f32 * 6.5, card_y0 + 88.0, 13.0, [0.96, 0.88, 0.78, 1.0]);

            let stats = format!(
                "KILLS: {}/{}   SECRETS: {}/{}",
                snap.kills, snap.total_monsters, snap.secrets, snap.total_secrets
            );
            self.draw_text(&stats, cx - stats.len() as f32 * 6.5, card_y0 + 116.0, 13.0, [1.0, 0.85, 0.35, 1.0]);

            if (snap.death_tics / 24) % 2 == 0 || snap.death_tics < 36 {
                let restart = "[R] / [SPACE] / [ENTER] RESTART LEVEL";
                self.draw_text(restart, cx - restart.len() as f32 * 7.0, card_y0 + 160.0, 14.0, [1.0, 0.95, 0.42, 1.0]);
            }
            let menu_hint = "[ESC] RETURN TO TITLE MENU";
            self.draw_text(menu_hint, cx - menu_hint.len() as f32 * 6.0, card_y0 + 194.0, 12.0, [0.82, 0.82, 0.86, 1.0]);
        }

        if overlay.show_pause && !snap.dead {
            self.push_quad(0.0, 0.0, w, h, white, [0.0, 0.0, 0.0, 0.58]);
            self.draw_text("PAUSED", cx - 54.0, h * 0.36, 18.0, [1.0, 0.3, 0.25, 1.0]);
            self.draw_text("ESC RESUME   M CHOOSE MAP   F4 STATS   F5 SAVE   F9 LOAD", cx - 306.0, h * 0.46, 11.0, [1.0, 0.95, 0.9, 1.0]);
        }
    }
}

fn build_mdl_frame_verts(model: &MdlModel, frame_idx: u32) -> Vec<MdlVertex> {
    let fi = (frame_idx as usize) % model.frames.len();
    let frame = &model.frames[fi];
    let mut out = Vec::with_capacity(model.triangles.len() * 3);
    for (ti, tri) in model.triangles.iter().enumerate() {
        let uvs = model.tri_uvs[ti];
        for k in 0..3 {
            let v = &frame.verts[tri.indices[k]];
            let shade = 0.72 + ((v.normal_idx as f32 / 162.0) * 0.5);
            out.push(MdlVertex {
                pos: quake_to_gpu(v.pos),
                uv: uvs[k],
                shade,
            });
        }
    }
    out
}

fn find_intermission_cam(map: &BspMap) -> Option<([f32; 3], f32, f32)> {
    let e = map.entities.iter().find(|e| e.classname() == "info_intermission")?;
    let pos = e.origin();
    let (pitch, yaw) = if let Some(m) = e.get("mangle") {
        let mut it = m.split_whitespace().filter_map(|p| p.parse::<f32>().ok());
        (it.next().unwrap_or(0.0), it.next().unwrap_or(0.0))
    } else {
        (0.0, e.angle())
    };
    Some((pos, pitch, yaw))
}

#[allow(clippy::too_many_arguments)]
fn build_world_gpu_resources(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bgl: &wgpu::BindGroupLayout,
    uniform_buf: &wgpu::Buffer,
    nearest_samp: &wgpu::Sampler,
    linear_samp: &wgpu::Sampler,
    map: &BspMap,
    pal: &QuakePalette,
    max_tex_dim: u32,
) -> (Vec<WorldVertex>, u32, Vec<GpuBrushSlice>, wgpu::BindGroup, bool) {
    let atlas_sz = max_tex_dim.clamp(1024, 4096);
    let mut tex_atlas = ShelfAtlas::new(atlas_sz, 120);
    let mut glow_atlas = ShelfAtlas::new(atlas_sz, 0);
    let fallback_rect = tex_atlas.insert(16, 16, &[135u8; 16 * 16 * 4]).unwrap();
    let _ = glow_atlas.insert(16, 16, &[0u8; 16 * 16 * 4]);

    let mut tex_rects: Vec<Rect> = Vec::with_capacity(map.textures.len());
    for t in &map.textures {
        if t.width == 0 || t.height == 0 || t.pixels.is_empty() {
            tex_rects.push(fallback_rect);
            continue;
        }
        let is_fence = t.kind == SurfaceKind::FenceAlpha;
        let (rgba, glow) = pal.expand_world_tex(&t.pixels, is_fence);
        let reg = tex_atlas.insert(t.width, t.height, &rgba).unwrap_or(fallback_rect);
        let _ = glow_atlas.insert(t.width, t.height, &glow);
        tex_rects.push(reg);
    }

    // Colored `.lit` (or grayscale) lightmap atlas.
    let lm_sz = max_tex_dim.clamp(1024, 4096);
    let mut lm_atlas = ShelfAtlas::new(lm_sz, 96);
    let fallback_lm = lm_atlas.insert(4, 4, &[140u8; 4 * 4 * 4]).unwrap();
    let has_lit = map.lit_rgb.is_some();

    let mut hidden_face = vec![false; map.faces.len()];
    let mut face_bmodel: Vec<Option<usize>> = vec![None; map.faces.len()];
    let mut movable_models: Vec<usize> = Vec::new();
    for ent in &map.entities {
        if let Some(m_idx) = ent.model_index() {
            if m_idx >= 1 {
                let cls = ent.classname();
                if let Some(model) = map.models.get(m_idx) {
                    let start = model.first_face as usize;
                    let end = (model.first_face + model.num_faces) as usize;
                    if cls.starts_with("trigger_") || cls == "info_notnull" || cls == "func_clip" {
                        for fi in start..end.min(hidden_face.len()) {
                            hidden_face[fi] = true;
                        }
                    } else if matches!(
                        cls,
                        "func_door" | "func_door_secret" | "func_plat" | "func_train" | "func_button"
                    ) {
                        movable_models.push(m_idx);
                        for fi in start..end.min(face_bmodel.len()) {
                            face_bmodel[fi] = Some(m_idx);
                        }
                    }
                }
            }
        }
    }

    let mut verts: Vec<WorldVertex> = Vec::with_capacity(map.faces.len() * 6);
    let mut emit_face = |face_idx: usize, out_verts: &mut Vec<WorldVertex>| {
        if hidden_face[face_idx] {
            return;
        }
        let face = &map.faces[face_idx];
        let Some(ti) = map.texinfos.get(face.texinfo as usize) else {
            return;
        };
        let tex_idx = ti.miptex.max(0) as usize;
        let tex_info = map.textures.get(tex_idx);
        if let Some(t) = tex_info {
            let nl = t.name.to_ascii_lowercase();
            if matches!(nl.as_str(), "trigger" | "clip" | "skip" | "hint" | "nodraw" | "origin" | "caulk" | "aaatrigger")
                || nl.ends_with("skip")
            {
                return;
            }
        }
        let reg = tex_rects.get(tex_idx).copied().unwrap_or(fallback_rect);
        let kind_f = match tex_info.map(|t| t.kind).unwrap_or(SurfaceKind::Normal) {
            SurfaceKind::Normal => 0.0,
            SurfaceKind::Sky => 1.0,
            SurfaceKind::Liquid => 2.0,
            SurfaceKind::FenceAlpha => 3.0,
        };

        // Pack face lightmap into atlas.
        let lm_reg = if kind_f == 0.0 || kind_f == 3.0 {
            if face.light_ofs >= 0 {
                let sz = (face.lm_w * face.lm_h) as usize;
                let mut lm_rgba = Vec::with_capacity(sz * 4);
                if let Some(lit) = &map.lit_rgb {
                    let base = (face.light_ofs as usize).saturating_mul(3);
                    if base + sz * 3 <= lit.len() {
                        for p in 0..sz {
                            lm_rgba.extend_from_slice(&[lit[base + p * 3], lit[base + p * 3 + 1], lit[base + p * 3 + 2], 255]);
                        }
                    }
                } else {
                    let base = face.light_ofs as usize;
                    if base + sz <= map.lighting.len() {
                        for p in 0..sz {
                            let l = map.lighting[base + p];
                            lm_rgba.extend_from_slice(&[l, l, l, 255]);
                        }
                    }
                }
                if lm_rgba.len() == sz * 4 {
                    lm_atlas.insert(face.lm_w, face.lm_h, &lm_rgba).unwrap_or(fallback_lm)
                } else {
                    fallback_lm
                }
            } else {
                fallback_lm
            }
        } else {
            fallback_lm
        };

        let pts = map.face_vertices(face);
        if pts.len() < 3 {
            return;
        }
        let tw = reg.w.max(1) as f32;
        let th = reg.h.max(1) as f32;
        let make_v = |p: [f32; 3]| -> WorldVertex {
            let s = p[0] * ti.s_vec[0] + p[1] * ti.s_vec[1] + p[2] * ti.s_vec[2] + ti.s_vec[3];
            let t = p[0] * ti.t_vec[0] + p[1] * ti.t_vec[1] + p[2] * ti.t_vec[2] + ti.t_vec[3];
            let lu = ((s - face.min_s) / 16.0 + 0.5) / face.lm_w.max(1) as f32;
            let lv = ((t - face.min_t) / 16.0 + 0.5) / face.lm_h.max(1) as f32;
            WorldVertex {
                pos: quake_to_gpu(p),
                uv: [s / tw, t / th],
                atlas_rect: [reg.u0, reg.v0, reg.u1, reg.v1],
                lm_uv: [
                    lm_reg.u0 + (lm_reg.u1 - lm_reg.u0) * lu.clamp(0.0, 1.0),
                    lm_reg.v0 + (lm_reg.v1 - lm_reg.v0) * lv.clamp(0.0, 1.0),
                ],
                kind: kind_f,
            }
        };
        let v0 = make_v(pts[0]);
        for k in 1..pts.len() - 1 {
            out_verts.push(v0);
            out_verts.push(make_v(pts[k]));
            out_verts.push(make_v(pts[k + 1]));
        }
    };

    // 1) Static world faces (model 0, func_wall, func_illusionary).
    for face_idx in 0..map.faces.len() {
        if face_bmodel[face_idx].is_none() {
            emit_face(face_idx, &mut verts);
        }
    }
    let static_vert_count = verts.len() as u32;

    // 2) Movable brush model slices (doors, plats, trains, buttons) emitted contiguously.
    let mut brush_slices = Vec::with_capacity(movable_models.len());
    for m_idx in movable_models {
        if let Some(model) = map.models.get(m_idx) {
            let first_vert = verts.len() as u32;
            let start = model.first_face as usize;
            let end = (model.first_face + model.num_faces) as usize;
            for face_idx in start..end.min(map.faces.len()) {
                if face_bmodel[face_idx] == Some(m_idx) {
                    emit_face(face_idx, &mut verts);
                }
            }
            let vert_count = verts.len() as u32 - first_vert;
            if vert_count > 0 {
                brush_slices.push(GpuBrushSlice { model_index: m_idx, first_vert, vert_count });
            }
        }
    }

    let tex_t = upload_rgba(device, queue, "tex_atlas", tex_atlas.size, tex_atlas.size, &tex_atlas.rgba, wgpu::TextureFormat::Rgba8UnormSrgb);
    let glow_t = upload_rgba(device, queue, "glow_atlas", glow_atlas.size, glow_atlas.size, &glow_atlas.rgba, wgpu::TextureFormat::Rgba8UnormSrgb);
    let lm_t = upload_rgba(device, queue, "lm_atlas", lm_atlas.size, lm_atlas.size, &lm_atlas.rgba, wgpu::TextureFormat::Rgba8Unorm);

    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("world_bg"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniform_buf,
                    offset: 0,
                    size: std::num::NonZeroU64::new(std::mem::size_of::<WorldUniform>() as u64),
                }),
            },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&tex_t.create_view(&Default::default())) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&glow_t.create_view(&Default::default())) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&lm_t.create_view(&Default::default())) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(nearest_samp) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(linear_samp) },
        ],
    });
    (verts, static_vert_count, brush_slices, bg, has_lit)
}

fn upload_rgba(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, w: u32, h: u32, rgba: &[u8], format: wgpu::TextureFormat) -> wgpu::Texture {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        rgba,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    t
}

fn create_depth(device: &wgpu::Device, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lq_depth"),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let v = t.create_view(&Default::default());
    (t, v)
}
