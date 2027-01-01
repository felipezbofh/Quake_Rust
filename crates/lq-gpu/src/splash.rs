//! Lightweight GPU First-Run Asset Download screen.
//!
//! Reuses `shaders/hud.wgsl` and `HudVertex` with an embedded pure-Rust 5×7 bitmap font
//! so it renders immediately with zero dependency on `Vfs`, `BspMap`, or `gfx.wad`.

use std::sync::Arc;

use anyhow::{Context, Result};
use winit::window::Window;

use crate::{upload_rgba, HudVertex, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadItemStatus {
    Pending,
    Active,
    Done,
    Warning,
    Failed,
}

#[derive(Clone, Debug)]
pub struct DownloadScreenState {
    pub assets_dir: String,
    pub items: Vec<(String, DownloadItemStatus)>,
    pub active_index: usize,
    pub active_label: String,
    pub active_bytes: u64,
    pub active_total: Option<u64>,
    pub completed_count: usize,
    pub total_count: usize,
    pub status_note: Option<String>,
    pub error: Option<String>,
}

const FONT_ATLAS_W: u32 = 128;
const FONT_ATLAS_H: u32 = 64;
const GLYPH_CELL_W: u32 = 8;
const GLYPH_CELL_H: u32 = 8;
const GLYPH_COLS: u32 = 16;

/// Embedded 5×7 uppercase ASCII bitmap font (covers ASCII 32..=95: space, punctuation, 0-9, A-Z).
fn glyph_5x7(ch: u8) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        b'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        b'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        b'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        b'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        b'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        b'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        b'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        b'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        b'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        b'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        b'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        b'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        b'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        b'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        b'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        b'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        b'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        b'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        b'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        b'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        b'0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        b'1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        b'3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        b'4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        b'5' => [0b11111, 0b10000, 0b10000, 0b11110, 0b00001, 0b00001, 0b11110],
        b'6' => [0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        b'7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        b'8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        b'9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        b'.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        b',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00100, 0b01000],
        b':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        b';' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b00100, 0b01000],
        b'/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        b'\\' => [0b10000, 0b01000, 0b01000, 0b00100, 0b00010, 0b00010, 0b00001],
        b'-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        b'_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        b'[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        b']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        b'(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        b')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        b'%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        b'!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        b'?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0b00000, 0b00100],
        b'+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        b'=' => [0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000],
        b'>' => [0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000],
        b'<' => [0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010],
        b'\'' => [0b00100, 0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000],
        b'"' => [0b01010, 0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000],
        b'#' => [0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0b00000],
        b'*' => [0b00000, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0b00000],
        b'&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        b'~' => [0b00000, 0b00000, 0b01001, 0b10110, 0b00000, 0b00000, 0b00000],
        b'@' => [0b01110, 0b10001, 0b10111, 0b10101, 0b10111, 0b10000, 0b01110],
        b'$' => [0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100],
        b'^' => [0b00100, 0b01010, 0b10001, 0b00000, 0b00000, 0b00000, 0b00000],
        _ => [0u8; 7],
    }
}

/// Build the `128×64` RGBA font atlas (ASCII 32..=95). Cell 0 (`' '`) is filled solid white so
/// `white_rect` can sample cleanly with zero bleed (`draw_text` skips spaces).
fn build_font_atlas() -> (Vec<u8>, Rect) {
    let mut rgba = vec![0u8; (FONT_ATLAS_W * FONT_ATLAS_H * 4) as usize];

    // Cell 0 (space): solid white so `white_rect` can sample cleanly with zero bleed.
    for y in 0..GLYPH_CELL_H {
        for x in 0..GLYPH_CELL_W {
            let off = ((y * FONT_ATLAS_W + x) * 4) as usize;
            rgba[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }

    // Cells 1..=63: ASCII 33..=95 (all uppercase + digits + punctuation).
    for ch in 33u8..=95u8 {
        let idx = (ch - 32) as u32;
        let col = idx % GLYPH_COLS;
        let row = idx / GLYPH_COLS;
        let ox = col * GLYPH_CELL_W;
        let oy = row * GLYPH_CELL_H;
        let bits = glyph_5x7(ch);
        for (ry, row_mask) in bits.iter().enumerate() {
            for rx in 0..5u32 {
                if (row_mask >> (4 - rx)) & 1 == 1 {
                    let px = ox + 1 + rx;
                    let py = oy + ry as u32;
                    let off = ((py * FONT_ATLAS_W + px) * 4) as usize;
                    rgba[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
    }

    let white_rect = Rect {
        u0: 2.0 / FONT_ATLAS_W as f32,
        v0: 2.0 / FONT_ATLAS_H as f32,
        u1: 6.0 / FONT_ATLAS_W as f32,
        v1: 6.0 / FONT_ATLAS_H as f32,
        w: 4,
        h: 4,
    };
    (rgba, white_rect)
}

fn glyph_rect(ch: u8) -> Rect {
    let uc = ch.to_ascii_uppercase();
    let clamped = if (33..=95).contains(&uc) { uc } else { b'?' };
    let idx = (clamped - 32) as u32;
    let col = idx % GLYPH_COLS;
    let row = idx / GLYPH_COLS;
    let x0 = (col * GLYPH_CELL_W) as f32 + 0.5;
    let y0 = (row * GLYPH_CELL_H) as f32;
    let x1 = x0 + 7.0;
    let y1 = y0 + 7.5;
    Rect {
        u0: x0 / FONT_ATLAS_W as f32,
        v0: y0 / FONT_ATLAS_H as f32,
        u1: x1 / FONT_ATLAS_W as f32,
        v1: y1 / FONT_ATLAS_H as f32,
        w: 7,
        h: 8,
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return s.chars().take(max_chars).collect();
    }
    let tail: String = s
        .chars()
        .rev()
        .take(max_chars - 3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("...{tail}")
}

pub struct SplashRenderer {
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    surface_cfg: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    width: u32,
    height: u32,
    pipeline: wgpu::RenderPipeline,
    bg: wgpu::BindGroup,
    vbuf: wgpu::Buffer,
    capacity: usize,
    verts: Vec<HudVertex>,
    white_rect: Rect,
}

impl SplashRenderer {
    pub fn new_windowed(window: Arc<Window>, vsync: bool) -> Result<Self> {
        let size = window.inner_size();
        let w = size.width.max(320);
        let h = size.height.max(200);
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let surface = instance.create_surface(window).context("create splash surface")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .context("request splash adapter")?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("lq_splash_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: Default::default(),
            },
            None,
        ))
        .context("request splash device")?;
        let surface_cfg = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: w,
            height: h,
            present_mode: if vsync {
                wgpu::PresentMode::AutoVsync
            } else {
                wgpu::PresentMode::AutoNoVsync
            },
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &surface_cfg);

        let (atlas_rgba, white_rect) = build_font_atlas();
        let tex = upload_rgba(
            &device,
            &queue,
            "splash_font_atlas",
            FONT_ATLAS_W,
            FONT_ATLAS_H,
            &atlas_rgba,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let samp = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("splash_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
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
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("splash_bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&tex.create_view(&Default::default())),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&samp),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("splash_hud.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/hud.wgsl").into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("splash_pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("splash_pipeline"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[HudVertex::LAYOUT],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let capacity = 8192 * 6;
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("splash_vbuf"),
            size: (capacity * std::mem::size_of::<HudVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            _instance: instance,
            surface,
            surface_cfg,
            device,
            queue,
            width: w,
            height: h,
            pipeline,
            bg,
            vbuf,
            capacity,
            verts: Vec::with_capacity(4096),
            white_rect,
        })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.width = w;
        self.height = h;
        self.surface_cfg.width = w;
        self.surface_cfg.height = h;
        self.surface.configure(&self.device, &self.surface_cfg);
    }

    fn push_quad(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: Rect, color: [f32; 4]) {
        if self.verts.len() + 6 > self.capacity {
            return;
        }
        let inv_w = 2.0 / self.width as f32;
        let inv_h = 2.0 / self.height as f32;
        let nx0 = x0 * inv_w - 1.0;
        let nx1 = x1 * inv_w - 1.0;
        let ny0 = 1.0 - y0 * inv_h;
        let ny1 = 1.0 - y1 * inv_h;
        self.verts.push(HudVertex { ndc: [nx0, ny0], uv: [r.u0, r.v0], color });
        self.verts.push(HudVertex { ndc: [nx1, ny0], uv: [r.u1, r.v0], color });
        self.verts.push(HudVertex { ndc: [nx1, ny1], uv: [r.u1, r.v1], color });
        self.verts.push(HudVertex { ndc: [nx0, ny0], uv: [r.u0, r.v0], color });
        self.verts.push(HudVertex { ndc: [nx1, ny1], uv: [r.u1, r.v1], color });
        self.verts.push(HudVertex { ndc: [nx0, ny1], uv: [r.u0, r.v1], color });
    }

    fn draw_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        let wr = self.white_rect;
        self.push_quad(x, y, x + w, y + h, wr, color);
    }

    fn draw_border(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, color: [f32; 4]) {
        self.draw_rect(x, y, w, t, color);
        self.draw_rect(x, y + h - t, w, t, color);
        self.draw_rect(x, y, t, h, color);
        self.draw_rect(x + w - t, y, t, h, color);
    }

    fn draw_text(&mut self, text: &str, mut x: f32, y: f32, size: f32, color: [f32; 4]) {
        let step = size * 0.92;
        for b in text.bytes() {
            if b == b' ' {
                x += step;
                continue;
            }
            let r = glyph_rect(b);
            self.push_quad(x, y, x + size, y + size * 1.15, r, color);
            x += step;
        }
    }

    fn build_geometry(&mut self, state: &DownloadScreenState) {
        self.verts.clear();
        let w = self.width as f32;
        let h = self.height as f32;
        let scale = (w / 1280.0).min(h / 720.0).clamp(0.65, 1.35);

        let card_w = (760.0 * scale).min(w - 40.0);
        let card_h = (470.0 * scale).min(h - 40.0);
        let cx = (w - card_w) * 0.5;
        let cy = (h - card_h) * 0.5;
        let pad = 32.0 * scale;

        // Subtle industrial background accent strips
        self.draw_rect(0.0, 0.0, w, 4.0 * scale, [0.78, 0.52, 0.14, 0.9]);
        self.draw_rect(0.0, h - 4.0 * scale, w, 4.0 * scale, [0.78, 0.52, 0.14, 0.9]);

        // Card drop shadow + surface + gold border
        self.draw_rect(cx + 6.0, cy + 8.0, card_w, card_h, [0.0, 0.0, 0.0, 0.55]);
        self.draw_rect(cx, cy, card_w, card_h, [0.08, 0.07, 0.06, 0.96]);
        self.draw_border(cx, cy, card_w, card_h, 2.0, [0.68, 0.45, 0.14, 0.95]);
        self.draw_rect(cx + 2.0, cy + 2.0, card_w - 4.0, 4.0 * scale, [0.85, 0.55, 0.16, 0.85]);

        // Title block
        let mut y = cy + pad;
        self.draw_text("LIBREQUAKE-RS", cx + pad, y, 28.0 * scale, [0.96, 0.72, 0.24, 1.0]);
        y += 38.0 * scale;
        self.draw_text("FIRST-RUN ASSET DOWNLOAD", cx + pad, y, 16.0 * scale, [0.86, 0.82, 0.74, 1.0]);
        y += 28.0 * scale;

        let dir_label = format!("ASSETS DIR: {}", truncate_chars(&state.assets_dir, 54));
        self.draw_text(&dir_label, cx + pad, y, 10.5 * scale, [0.58, 0.56, 0.52, 1.0]);
        y += 24.0 * scale;

        self.draw_rect(cx + pad, y, card_w - pad * 2.0, 1.0, [0.35, 0.28, 0.20, 0.8]);
        y += 18.0 * scale;

        // Pack status checklist
        let row_h = 28.0 * scale;
        for (idx, (label, status)) in state.items.iter().enumerate() {
            let (tag, tag_col, text_col) = match status {
                DownloadItemStatus::Pending => ("[  ]", [0.48, 0.48, 0.48, 1.0], [0.58, 0.56, 0.52, 1.0]),
                DownloadItemStatus::Active => ("[>>]", [0.98, 0.76, 0.22, 1.0], [0.98, 0.94, 0.86, 1.0]),
                DownloadItemStatus::Done => ("[OK]", [0.32, 0.86, 0.42, 1.0], [0.82, 0.90, 0.82, 1.0]),
                DownloadItemStatus::Warning => ("[WARN]", [0.95, 0.64, 0.16, 1.0], [0.90, 0.76, 0.54, 1.0]),
                DownloadItemStatus::Failed => ("[FAIL]", [0.96, 0.28, 0.24, 1.0], [0.96, 0.64, 0.62, 1.0]),
            };
            if idx == state.active_index && matches!(status, DownloadItemStatus::Active) {
                self.draw_rect(
                    cx + pad - 8.0 * scale,
                    y - 3.0 * scale,
                    card_w - pad * 2.0 + 16.0 * scale,
                    row_h - 4.0 * scale,
                    [0.24, 0.17, 0.08, 0.55],
                );
            }
            self.draw_text(tag, cx + pad, y, 12.0 * scale, tag_col);
            self.draw_text(
                &truncate_chars(label, 44),
                cx + pad + 72.0 * scale,
                y,
                12.0 * scale,
                text_col,
            );
            y += row_h;
        }

        y += 14.0 * scale;
        self.draw_rect(cx + pad, y, card_w - pad * 2.0, 1.0, [0.35, 0.28, 0.20, 0.8]);
        y += 20.0 * scale;

        // Active item progress bar
        let bar_w = card_w - pad * 2.0;
        let bar_h = 20.0 * scale;
        let active_txt = if let Some(note) = &state.status_note {
            format!("{} ({note})", truncate_chars(&state.active_label, 30))
        } else {
            truncate_chars(&state.active_label, 46)
        };
        self.draw_text(&active_txt, cx + pad, y, 11.5 * scale, [0.94, 0.88, 0.72, 1.0]);

        let metric = if let Some(total) = state.active_total.filter(|&t| t > 0) {
            let pct = ((state.active_bytes as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
            format!(
                "{:.1}/{:.1} MB ({pct:.0}%)",
                state.active_bytes as f64 / 1_048_576.0,
                total as f64 / 1_048_576.0
            )
        } else if state.active_bytes > 0 {
            format!("{:.1} MB", state.active_bytes as f64 / 1_048_576.0)
        } else {
            String::new()
        };
        if !metric.is_empty() {
            let mw = metric.len() as f32 * 10.5 * scale * 0.92;
            self.draw_text(
                &metric,
                cx + pad + bar_w - mw,
                y,
                10.5 * scale,
                [0.98, 0.76, 0.26, 1.0],
            );
        }
        y += 22.0 * scale;

        let active_frac = if let Some(total) = state.active_total.filter(|&t| t > 0) {
            (state.active_bytes as f32 / total as f32).clamp(0.0, 1.0)
        } else if state.completed_count >= state.total_count && state.total_count > 0 {
            1.0
        } else {
            0.0
        };
        self.draw_rect(cx + pad, y, bar_w, bar_h, [0.03, 0.03, 0.03, 0.95]);
        self.draw_border(cx + pad, y, bar_w, bar_h, 1.5, [0.46, 0.34, 0.18, 0.95]);
        if active_frac > 0.0 {
            self.draw_rect(
                cx + pad + 2.0,
                y + 2.0,
                (bar_w - 4.0) * active_frac,
                bar_h - 4.0,
                [0.90, 0.62, 0.16, 1.0],
            );
        }
        y += bar_h + 18.0 * scale;

        // Overall progress bar
        let total = state.total_count.max(1) as f32;
        let overall_frac = ((state.completed_count as f32 + active_frac.min(0.99)) / total).clamp(0.0, 1.0);
        let overall_label = format!("OVERALL PROGRESS: {} / {}", state.completed_count, state.total_count);
        self.draw_text(&overall_label, cx + pad, y, 10.5 * scale, [0.72, 0.70, 0.64, 1.0]);
        y += 18.0 * scale;
        let obar_h = 12.0 * scale;
        self.draw_rect(cx + pad, y, bar_w, obar_h, [0.03, 0.03, 0.03, 0.95]);
        self.draw_border(cx + pad, y, bar_w, obar_h, 1.0, [0.38, 0.30, 0.18, 0.9]);
        if overall_frac > 0.0 {
            self.draw_rect(
                cx + pad + 2.0,
                y + 2.0,
                (bar_w - 4.0) * overall_frac,
                obar_h - 4.0,
                [0.34, 0.72, 0.38, 0.95],
            );
        }

        // Error banner or footer prompt
        let foot_y = cy + card_h - 38.0 * scale;
        if let Some(err) = &state.error {
            let err_y = foot_y - 34.0 * scale;
            self.draw_rect(cx + pad, err_y, bar_w, 26.0 * scale, [0.42, 0.06, 0.06, 0.9]);
            self.draw_border(cx + pad, err_y, bar_w, 26.0 * scale, 1.0, [0.95, 0.30, 0.24, 0.95]);
            self.draw_text(
                &format!("ERROR: {}", truncate_chars(err, 52)),
                cx + pad + 8.0 * scale,
                err_y + 7.0 * scale,
                10.0 * scale,
                [1.0, 0.85, 0.82, 1.0],
            );
            self.draw_text(
                "[R] RETRY     [ESC] QUIT",
                cx + pad,
                foot_y,
                12.0 * scale,
                [0.98, 0.76, 0.28, 1.0],
            );
        } else {
            self.draw_text(
                "OPEN ASSETS VERIFIED WITH SHA-256   -   ESC TO CANCEL",
                cx + pad,
                foot_y,
                10.5 * scale,
                [0.54, 0.52, 0.48, 1.0],
            );
        }
    }

    pub fn render(&mut self, state: &DownloadScreenState) -> Result<()> {
        self.build_geometry(state);
        if !self.verts.is_empty() {
            self.queue.write_buffer(&self.vbuf, 0, bytemuck::cast_slice(&self.verts));
        }

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.surface_cfg);
                return Ok(());
            }
            Err(_) => return Ok(()),
        };
        let view = frame.texture.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("splash_enc"),
        });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("splash_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.04,
                            g: 0.035,
                            b: 0.03,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if !self.verts.is_empty() {
                rp.set_pipeline(&self.pipeline);
                rp.set_bind_group(0, &self.bg, &[]);
                rp.set_vertex_buffer(0, self.vbuf.slice(..));
                rp.draw(0..self.verts.len() as u32, 0..1);
            }
        }
        self.queue.submit(Some(enc.finish()));
        frame.present();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_atlas_rasterizes_all_supported_glyphs() {
        let (rgba, white_rect) = build_font_atlas();
        assert_eq!(rgba.len(), (FONT_ATLAS_W * FONT_ATLAS_H * 4) as usize);
        assert!(white_rect.u1 > white_rect.u0 && white_rect.v1 > white_rect.v0);

        for ch in 33u8..=95u8 {
            let r = glyph_rect(ch);
            assert!(r.u0 >= 0.0 && r.u1 <= 1.0 && r.u1 > r.u0, "bad UVs for char {}", ch as char);
            assert!(r.v0 >= 0.0 && r.v1 <= 1.0 && r.v1 > r.v0, "bad UVs for char {}", ch as char);
        }
        // Check 'A' has lit pixels and space cell is solid white.
        let space_alpha = rgba[3];
        assert_eq!(space_alpha, 255);
        assert!(glyph_5x7(b'a').iter().any(|&row| row != 0));
        assert!(glyph_5x7(b'9').iter().any(|&row| row != 0));
        assert!(glyph_5x7(b'/').iter().any(|&row| row != 0));
    }
}
