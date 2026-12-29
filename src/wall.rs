//! Draws the wall. Every photo is one instance of one quad, so fifty thousand
//! of them cost a single draw call, and the glide between arrangements happens
//! entirely on the graphics card.
use crate::decode::{self, Mips, TINY, TINY_BYTES};
use crate::stream::{TILE_MIPS, What};
use bytemuck::{Pod, Zeroable};
use eframe::egui_wgpu::{self, wgpu};
use std::collections::HashMap;

/// Length of one photo's journey, and the most any of them waits to leave.
pub const SECONDS: f32 = 0.95;
pub const MAX_DELAY: f32 = 0.45;

const PAGE: u32 = 2048;
const TINY_MIPS: u32 = 5;
const NONE: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub struct Bird {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub size_from: f32,
    pub size_to: f32,
    pub delay: f32,
    pub aspect: f32,
}

/// All photos on the move from one arrangement to the next.
#[derive(Default)]
pub struct Flock(pub Vec<Bird>);

impl Flock {
    /// Where a photo is `t` seconds after setting off: x, y, size.
    /// The same sums as `vs` in wall.wgsl.
    pub fn at(&self, id: usize, t: f32) -> [f32; 3] {
        let b = &self.0[id];
        if t >= SECONDS + b.delay {
            return [b.to[0], b.to[1], b.size_to];
        }
        let t = ((t - b.delay) / SECONDS).clamp(0.0, 1.0);
        let t = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let (dx, dy) = (b.to[0] - b.from[0], b.to[1] - b.from[1]);
        let k = 0.12 * (t * std::f32::consts::PI).sin();
        [b.from[0] + dx * t - dy * k, b.from[1] + dy * t + dx * k, b.size_from + (b.size_to - b.size_from) * t]
    }

    /// Sends every photo from where it is now to its new place.
    pub fn send(&mut self, now: f32, cells: &[Option<[f32; 2]>], aspects: impl Iterator<Item = f32>, width: f32, still: bool) {
        let mut next = Vec::with_capacity(cells.len());
        for (id, (cell, aspect)) in cells.iter().zip(aspects).enumerate() {
            let old = (id < self.0.len()).then(|| self.at(id, now)).filter(|o| o[2] > 0.001);
            let to = cell.or(old.map(|o| [o[0], o[1]])).unwrap_or([0.0, 0.0]);
            let from = old.map_or(to, |o| [o[0], o[1]]);
            let size_to = if cell.is_some() { 1.0 } else { 0.0 };
            let moves = from != to || old.map_or(0.0, |o| o[2]) != size_to;
            let jitter = ((id as u32).wrapping_mul(2_654_435_769) >> 16) as f32 / 65_536.0;
            let delay = if moves { (to[0] / width.max(1.0)).clamp(0.0, 1.0) * MAX_DELAY * 0.7 + jitter * MAX_DELAY * 0.3 } else { 0.0 };
            let mut b = Bird { from, to, size_from: old.map_or(0.0, |o| o[2]), size_to, delay, aspect };
            if still {
                (b.from, b.size_from, b.delay) = (b.to, b.size_to, 0.0);
            }
            next.push(b);
        }
        self.0 = next;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Live {
    slots: [u32; 3],
    since: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Globals {
    pub center: [f32; 2],
    pub window: [f32; 2],
    pub scale: f32,
    pub now: f32,
    pub anim: f32,
    pub uncrop: f32,
    pub focus: f32,
    pub focus_id: f32,
    pub hover_id: f32,
    pub encode: f32,
    pub per_tiny: f32,
    pub per_small: f32,
    pub per_large: f32,
    pub pad: f32,
}

/// A fixed number of texture slots shared by whichever photos need them most.
pub struct Slots {
    owner: Vec<u32>,
    used: Vec<u64>,
    of: HashMap<u32, u32>,
    /// Slots by age, oldest last; rebuilt when it runs dry.
    spare: Vec<u32>,
    frame: u64,
}

impl Slots {
    pub fn new(n: usize) -> Self {
        Self { owner: vec![NONE; n], used: vec![0; n], of: HashMap::new(), spare: Vec::new(), frame: 1 }
    }

    pub fn tick(&mut self) {
        self.frame += 1;
        self.spare.clear();
    }

    /// Marks a photo as on screen. False if it has no slot yet.
    pub fn touch(&mut self, id: u32) -> bool {
        let Some(s) = self.of.get(&id) else { return false };
        self.used[*s as usize] = self.frame;
        true
    }

    /// Finds a slot, evicting whatever was seen longest ago but never a photo
    /// that is on screen now. Returns the slot and who lost it.
    pub fn claim(&mut self, id: u32) -> Option<(u32, Option<u32>)> {
        if let Some(s) = self.of.get(&id) {
            return Some((*s, None));
        }
        if self.spare.is_empty() {
            self.spare = (0..self.owner.len() as u32).filter(|s| self.used[*s as usize] < self.frame).collect();
            self.spare.sort_unstable_by_key(|s| std::cmp::Reverse(self.used[*s as usize]));
        }
        let s = loop {
            let s = self.spare.pop()?;
            if self.used[s as usize] < self.frame {
                break s;
            }
        };
        let old = std::mem::replace(&mut self.owner[s as usize], id);
        let lost = (old != NONE).then_some(old);
        if let Some(o) = lost {
            self.of.remove(&o);
        }
        self.of.insert(id, s);
        self.used[s as usize] = self.frame;
        Some((s, lost))
    }

    pub fn forget(&mut self, id: u32) -> bool {
        let Some(s) = self.of.remove(&id) else { return false };
        self.owner[s as usize] = NONE;
        self.used[s as usize] = 0;
        true
    }

    pub fn len(&self) -> usize {
        self.of.len()
    }

    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }
}

struct Tier {
    tex: wgpu::Texture,
    slots: Slots,
    tile: u32,
}

struct Sheet {
    bind: wgpu::BindGroup,
    bytes: usize,
    used: u64,
    full: bool,
}

pub struct Wall {
    device: wgpu::Device,
    queue: wgpu::Queue,
    birds_pipe: wgpu::RenderPipeline,
    photo_pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    photo_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    bind: wgpu::BindGroup,
    birds: wgpu::Buffer,
    live_buf: wgpu::Buffer,
    live: Vec<Live>,
    live_dirty: (usize, usize),
    tiny: wgpu::Texture,
    tiny_dirty: std::collections::BTreeSet<u32>,
    small: Tier,
    large: Tier,
    photos: HashMap<u32, Sheet>,
    frame: u64,
    encode: f32,
    pub max_side: u32,
    pub count: usize,
}

/// What one frame draws, handed to egui's painter.
pub struct Scene {
    birds_pipe: wgpu::RenderPipeline,
    photo_pipe: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    birds: wgpu::Buffer,
    live: wgpu::Buffer,
    count: u32,
    photos: Vec<(u32, wgpu::BindGroup)>,
}

impl egui_wgpu::CallbackTrait for Scene {
    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, _: &egui_wgpu::CallbackResources) {
        if self.count == 0 {
            return;
        }
        pass.set_vertex_buffer(0, self.birds.slice(..));
        pass.set_vertex_buffer(1, self.live.slice(..));
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_pipeline(&self.birds_pipe);
        pass.draw(0..4, 0..self.count);
        pass.set_pipeline(&self.photo_pipe);
        for (id, b) in &self.photos {
            pass.set_bind_group(1, b, &[]);
            pass.draw(0..4, *id..*id + 1);
        }
    }
}

/// Memory for photos shown sharp, in bytes.
const PHOTO_BUDGET: usize = 420 << 20;

impl Wall {
    pub fn new(rs: &egui_wgpu::RenderState, screen_pixels: f64) -> Self {
        let (device, queue) = (rs.device.clone(), rs.queue.clone());
        let limits = device.limits();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("wall"), source: wgpu::ShaderSource::Wgsl(include_str!("wall.wgsl").into()) });
        let tex = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension, multisampled: false },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wall"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                tex(2, wgpu::TextureViewDimension::D2Array),
                tex(3, wgpu::TextureViewDimension::D2Array),
                tex(4, wgpu::TextureViewDimension::D2Array),
            ],
        });
        let photo_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("photo"), entries: &[tex(0, wgpu::TextureViewDimension::D2)] });
        let pipe = |frag: &str, layouts: &[Option<&wgpu::BindGroupLayout>]| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: layouts, immediate_size: 0 });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(frag),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: size_of::<Bird>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: size_of::<Live>() as u64,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &wgpu::vertex_attr_array![2 => Uint32x3, 3 => Float32x3],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(frag),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: rs.target_format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Room for every tile the screen can show at once, plus a third.
        let layers = |tile: u32, from_px: f64| {
            let shown = screen_pixels / (from_px * from_px) * 1.35 + 64.0;
            ((shown / f64::from((PAGE / tile).pow(2))).ceil() as u32).clamp(2, limits.max_texture_array_layers)
        };
        let tier = |tile: u32, from_px: f64| {
            let n = layers(tile, from_px);
            Tier { tex: atlas(&device, n, TILE_MIPS), slots: Slots::new((n * (PAGE / tile).pow(2)) as usize), tile }
        };
        let (small, large) = (tier(decode::SMALL, SMALL_FROM), tier(decode::LARGE, LARGE_FROM));
        let tiny = atlas(&device, 2, TINY_MIPS);
        let bind = bind(&device, &layout, &globals, &sampler, [&tiny, &small.tex, &large.tex]);
        Self {
            birds_pipe: pipe("fs", &[Some(&layout)]),
            photo_pipe: pipe("fs_photo", &[Some(&layout), Some(&photo_layout)]),
            birds: vertex(&device, 1024 * size_of::<Bird>()),
            live_buf: vertex(&device, 1024 * size_of::<Live>()),
            live: Vec::new(),
            live_dirty: (usize::MAX, 0),
            tiny_dirty: Default::default(),
            photos: HashMap::new(),
            frame: 0,
            encode: if rs.target_format.is_srgb() { 0.0 } else { 1.0 },
            max_side: limits.max_texture_dimension_2d,
            count: 0,
            device,
            queue,
            layout,
            photo_layout,
            sampler,
            globals,
            bind,
            tiny,
            small,
            large,
        }
    }

    /// Takes the photos' new journeys.
    pub fn set_birds(&mut self, b: &[Bird]) {
        self.count = b.len();
        if b.is_empty() {
            return;
        }
        for id in self.live.len()..b.len() {
            self.live.push(Live { slots: [0, 0, id as u32], since: [-1.0; 3] });
            self.mark(id as u32);
        }
        let bytes: &[u8] = bytemuck::cast_slice(b);
        if self.birds.size() < bytes.len() as u64 {
            let room = b.len() * 3 / 2;
            self.birds = vertex(&self.device, room * size_of::<Bird>());
            self.live_buf = vertex(&self.device, room * size_of::<Live>());
            self.live_dirty = (0, self.live.len());
        }
        self.queue.write_buffer(&self.birds, 0, bytes);
        let per = (PAGE / TINY).pow(2);
        let need = (b.len() as u32).div_ceil(per);
        if need > self.tiny.depth_or_array_layers() {
            self.tiny = atlas(&self.device, (need + need / 4).min(self.device.limits().max_texture_array_layers), TINY_MIPS);
            self.bind = bind(&self.device, &self.layout, &self.globals, &self.sampler, [&self.tiny, &self.small.tex, &self.large.tex]);
            self.tiny_dirty.extend(0..(b.len() as u32).div_ceil(PAGE / TINY));
        }
    }

    pub fn tiny_changed(&mut self, id: u32) {
        self.tiny_dirty.insert(id / (PAGE / TINY));
    }

    /// Uploads changed tiny thumbnails, a row of 128 at a time.
    pub fn upload_tinies(&mut self, all: &[u8], rows: usize) -> bool {
        let per_row = PAGE / TINY;
        for _ in 0..rows {
            let Some(row) = self.tiny_dirty.pop_first() else { return false };
            let page = row / per_row;
            if page >= self.tiny.depth_or_array_layers() {
                continue;
            }
            let mut px = vec![26u8; (PAGE * TINY * 3) as usize];
            for i in 0..per_row {
                let at = (row * per_row + i) as usize * TINY_BYTES;
                let Some(t) = all.get(at..at + TINY_BYTES) else { break };
                for (y, line) in t.as_chunks::<{ (TINY * 3) as usize }>().0.iter().enumerate() {
                    let o = (y as u32 * PAGE + i * TINY) as usize * 3;
                    px[o..o + line.len()].copy_from_slice(line);
                }
            }
            // Mips stay inside each tile, because tiles are a power of two wide.
            let m = decode::mips(&decode::Rgb { w: PAGE, h: TINY, px }, TINY_MIPS);
            put(&self.queue, &self.tiny, (0, row % per_row * TINY, page), &m);
        }
        !self.tiny_dirty.is_empty()
    }

    fn mark(&mut self, id: u32) {
        let i = id as usize;
        self.live_dirty = (self.live_dirty.0.min(i), self.live_dirty.1.max(i + 1));
    }

    pub fn touch(&mut self, id: u32, what: What) -> bool {
        match what {
            What::Small => self.small.slots.touch(id),
            What::Large => self.large.slots.touch(id),
            What::View | What::Full => match self.photos.get_mut(&id) {
                Some(p) => {
                    p.used = self.frame;
                    p.full || what == What::View
                }
                None => false,
            },
        }
    }

    /// Accepts a picture that just arrived from disk.
    pub fn accept(&mut self, id: u32, what: What, m: &Mips, now: f32) {
        if id as usize >= self.live.len() {
            return;
        }
        if matches!(what, What::View | What::Full) {
            return self.accept_photo(id, m, what == What::Full, now);
        }
        let k = usize::from(what == What::Large);
        let tier = if k == 0 { &mut self.small } else { &mut self.large };
        let Some((slot, lost)) = tier.slots.claim(id) else { return };
        let n = PAGE / tier.tile;
        put(&self.queue, &tier.tex, (slot % (n * n) % n * tier.tile, slot % (n * n) / n * tier.tile, slot / (n * n)), m);
        if let Some(l) = lost {
            self.live[l as usize].since[k] = -1.0;
            self.mark(l);
        }
        let l = &mut self.live[id as usize];
        l.slots[k] = slot;
        l.since[k] = now;
        self.mark(id);
    }

    fn accept_photo(&mut self, id: u32, m: &Mips, full: bool, now: f32) {
        if self.photos.get(&id).is_some_and(|p| p.full) {
            return;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("photo"),
            size: wgpu::Extent3d { width: m.w, height: m.h, depth_or_array_layers: 1 },
            mip_level_count: m.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        put(&self.queue, &tex, (0, 0, 0), m);
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.photo_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&tex.create_view(&Default::default())) }],
        });
        let sheet = Sheet { bind, bytes: m.levels.iter().map(Vec::len).sum(), used: self.frame, full };
        if self.photos.insert(id, sheet).is_none() {
            self.live[id as usize].since[2] = now;
            self.mark(id);
        }
        while self.photos.values().map(|p| p.bytes).sum::<usize>() > PHOTO_BUDGET {
            let Some((old, _)) = self.photos.iter().filter(|(_, p)| p.used < self.frame).min_by_key(|(_, p)| p.used) else { break };
            let old = *old;
            self.drop_photo(old);
        }
    }

    fn drop_photo(&mut self, id: u32) {
        if self.photos.remove(&id).is_some() {
            self.live[id as usize].since[2] = -1.0;
            self.mark(id);
        }
    }

    /// The file changed: everything we hold of it is out of date.
    pub fn forget(&mut self, id: u32) {
        if id as usize >= self.live.len() {
            return;
        }
        self.drop_photo(id);
        for k in 0..2 {
            let tier = if k == 0 { &mut self.small } else { &mut self.large };
            if tier.slots.forget(id) {
                self.live[id as usize].since[k] = -1.0;
                self.mark(id);
            }
        }
    }

    pub fn begin(&mut self) {
        self.frame += 1;
        self.small.slots.tick();
        self.large.slots.tick();
    }

    /// `show` lists the photos drawn sharp, from their own textures.
    pub fn scene(&mut self, mut g: Globals, show: impl Iterator<Item = u32>) -> Scene {
        let (a, b) = self.live_dirty;
        if a < b {
            self.queue.write_buffer(&self.live_buf, (a * size_of::<Live>()) as u64, bytemuck::cast_slice(&self.live[a..b]));
            self.live_dirty = (usize::MAX, 0);
        }
        g.encode = self.encode;
        g.per_tiny = (PAGE / TINY) as f32;
        g.per_small = (PAGE / self.small.tile) as f32;
        g.per_large = (PAGE / self.large.tile) as f32;
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        Scene {
            birds_pipe: self.birds_pipe.clone(),
            photo_pipe: self.photo_pipe.clone(),
            bind: self.bind.clone(),
            birds: self.birds.clone(),
            live: self.live_buf.clone(),
            count: self.count as u32,
            photos: show.filter_map(|id| self.photos.get(&id).map(|p| (id, p.bind.clone()))).collect(),
        }
    }
}

/// On-screen size, in pixels, from which each sharper picture is worth having.
pub const SMALL_FROM: f64 = 22.0;
pub const LARGE_FROM: f64 = 90.0;
pub const VIEW_FROM: f64 = 330.0;

fn vertex(device: &wgpu::Device, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: None, size: size as u64, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
}

fn atlas(device: &wgpu::Device, layers: u32, mips: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("atlas"),
        // Two at least: some drivers mistake a one-page array for a plain texture.
        size: wgpu::Extent3d { width: PAGE, height: PAGE, depth_or_array_layers: layers.max(2) },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, globals: &wgpu::Buffer, sampler: &wgpu::Sampler, tex: [&wgpu::Texture; 3]) -> wgpu::BindGroup {
    let views = tex.map(|t| t.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() }));
    let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) }];
    entries.extend(views.iter().enumerate().map(|(i, v)| wgpu::BindGroupEntry { binding: i as u32 + 2, resource: wgpu::BindingResource::TextureView(v) }));
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
}

fn put(queue: &wgpu::Queue, tex: &wgpu::Texture, (x, y, z): (u32, u32, u32), m: &Mips) {
    for (l, px) in m.levels.iter().enumerate() {
        let (w, h) = ((m.w >> l).max(1), (m.h >> l).max(1));
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: l as u32, origin: wgpu::Origin3d { x: x >> l, y: y >> l, z }, aspect: wgpu::TextureAspect::All },
            px,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }
}
