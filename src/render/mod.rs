//! wgpu renderer: instanced glyph quads into an HDR scene texture, bloom,
//! composite into the target. Knows nothing about windows.

pub mod atlas;

use crate::anim::{CellLetter, Instance, Letters};
use atlas::Atlas;

const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const BLOOM_LEVELS: usize = 4;
const BLOOM_THRESHOLD: f32 = 0.6;
/// Where the letters start in the frame buffer. Uniform data needs 256-byte steps.
const CELLS_AT: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PassParams {
    a: [f32; 4],
    b: [f32; 4],
}

/// One fullscreen pass: a bind group (source, sampler, params) and its target.
struct Pass {
    bind: wgpu::BindGroup,
    target: usize,
}

/// Size-dependent resources, rebuilt on resize.
struct Targets {
    scene: wgpu::TextureView,
    /// Per level: [a, b] ping-pong views.
    levels: Vec<[wgpu::TextureView; 2]>,
    /// Flat list of views indexed by `Pass::target` (0 = scene, then a0, b0, a1, b1, ...).
    passes: Vec<(Pass, &'static str)>,
    composite_src: wgpu::BindGroup,
    /// Uniforms of the composite pass; holds the glow strength.
    composite_params: wgpu::Buffer,
    composite_levels: wgpu::BindGroup,
}

pub struct Renderer {
    width: u32,
    height: u32,
    cell: [f32; 2],
    uv_cell: [f32; 2],
    bloom_strength: f32,
    gamma_out: bool,
    /// What changes every frame, sent in one go: `Globals`, padded to
    /// `CELLS_AT`, then the cell letters, then the loose ones.
    frame: wgpu::Buffer,
    text_bind: wgpu::BindGroup,
    text_layout: wgpu::BindGroupLayout,
    atlas: wgpu::TextureView,
    cells_pipeline: wgpu::RenderPipeline,
    loose_pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    single_layout: wgpu::BindGroupLayout,
    levels_layout: wgpu::BindGroupLayout,
    bright: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    targets: Targets,
}

fn tex_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn make_texture(device: &wgpu::Device, w: u32, h: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("asciiglow target"),
            size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn uniform_buffer<T: bytemuck::Pod>(device: &wgpu::Device, v: &T) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::bytes_of(v),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

fn fullscreen_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    fs: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fs),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_full"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Renderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        atlas: &Atlas,
        bloom_strength: f32,
    ) -> Renderer {
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atlas"),
            size: wgpu::Extent3d { width: atlas.width, height: atlas.height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            atlas_tex.as_image_copy(),
            &atlas.pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(atlas.width), rows_per_image: Some(atlas.height) },
            wgpu::Extent3d { width: atlas.width, height: atlas.height, depth_or_array_layers: 1 },
        );
        let atlas_view = atlas_tex.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let text_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("text"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
                tex_entry(1),
                sampler_entry(2),
            ],
        });
        let cell = [atlas.cell_w as f32, atlas.cell_h as f32];
        let uv = atlas.uv(32);
        let uv_cell = [uv[2] - uv[0], uv[3] - uv[1]];
        let (frame, text_bind) = Self::frame_buffer(device, 1 << 18, &text_layout, &atlas_view, &sampler);
        let text_module = device.create_shader_module(wgpu::include_wgsl!("text.wgsl"));
        let text_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("text"),
            bind_group_layouts: &[Some(&text_layout)],
            immediate_size: 0,
        });
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let text_pipeline = |vs: &str, stride: usize, attributes: &[wgpu::VertexAttribute]| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(vs),
            layout: Some(&text_pl),
            vertex: wgpu::VertexState {
                module: &text_module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: stride as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes,
                })],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &text_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_FORMAT,
                    blend: Some(wgpu::BlendState { color: additive, alpha: additive }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let cells_pipeline = text_pipeline("vs_cells", size_of::<CellLetter>(), &wgpu::vertex_attr_array![1 => Unorm8x4, 2 => Uint16x2]);
        let loose_pipeline = text_pipeline("vs_loose", size_of::<Instance>(), &wgpu::vertex_attr_array![0 => Float32x2, 1 => Unorm8x4, 2 => Uint16x2]);

        let single_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pass"),
            entries: &[tex_entry(0), sampler_entry(1), uniform_entry(2, wgpu::ShaderStages::FRAGMENT)],
        });
        let levels_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("levels"),
            entries: &[tex_entry(0), tex_entry(1), tex_entry(2), tex_entry(3)],
        });
        let bloom_module = device.create_shader_module(wgpu::include_wgsl!("bloom.wgsl"));
        let single_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pass"),
            bind_group_layouts: &[Some(&single_layout)],
            immediate_size: 0,
        });
        let composite_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("composite"),
            bind_group_layouts: &[Some(&single_layout), Some(&levels_layout)],
            immediate_size: 0,
        });
        let bright = fullscreen_pipeline(device, &single_pl, &bloom_module, "fs_bright", SCENE_FORMAT);
        let blur = fullscreen_pipeline(device, &single_pl, &bloom_module, "fs_blur", SCENE_FORMAT);
        let composite = fullscreen_pipeline(device, &composite_pl, &bloom_module, "fs_composite", format);

        let gamma_out = !format.is_srgb();
        let targets = Self::build_targets(device, &single_layout, &levels_layout, &sampler, width, height, bloom_strength, gamma_out);
        Renderer {
            width,
            height,
            cell,
            uv_cell,
            bloom_strength,
            gamma_out,
            frame,
            text_bind,
            text_layout,
            atlas: atlas_view,
            cells_pipeline,
            loose_pipeline,
            sampler,
            single_layout,
            levels_layout,
            bright,
            blur,
            composite,
            targets,
        }
    }

    /// A buffer for `size` bytes of frame data, and the bindings that use it.
    fn frame_buffer(
        device: &wgpu::Device,
        size: u64,
        layout: &wgpu::BindGroupLayout,
        atlas: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals = wgpu::BufferBinding { buffer: &buffer, offset: 0, size: wgpu::BufferSize::new(CELLS_AT as u64) };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("text"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(globals) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(atlas) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        (buffer, bind)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_targets(
        device: &wgpu::Device,
        single: &wgpu::BindGroupLayout,
        levels_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
        bloom_strength: f32,
        gamma_out: bool,
    ) -> Targets {
        let scene = make_texture(device, width, height);
        let mut sizes = Vec::new();
        let (mut w, mut h) = (width, height);
        for _ in 0..BLOOM_LEVELS {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            sizes.push((w, h));
        }
        let levels: Vec<[wgpu::TextureView; 2]> =
            sizes.iter().map(|&(w, h)| [make_texture(device, w, h), make_texture(device, w, h)]).collect();

        let bind = |src: &wgpu::TextureView, params: PassParams| {
            let buf = uniform_buffer(device, &params);
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: single,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: buf.as_entire_binding() },
                ],
            })
        };
        // Target index: 1 + 2*level + (0 for a, 1 for b).
        let mut passes = Vec::new();
        let plain = PassParams { a: [0.0; 4], b: [BLOOM_THRESHOLD, bloom_strength, 0.0, 0.0] };
        for (i, &(w, h)) in sizes.iter().enumerate() {
            let texel = [1.0 / w as f32, 1.0 / h as f32];
            // The sideways blur also halves the size: it samples the larger
            // picture at the points a half-size copy would have.
            let hz = PassParams { a: [texel[0], texel[1], 1.0, 0.0], b: plain.b };
            let vt = PassParams { a: [texel[0], texel[1], 0.0, 1.0], b: plain.b };
            let (src, kind) = if i == 0 { (&scene, "bright") } else { (&levels[i - 1][0], "blur") };
            passes.push((Pass { bind: bind(src, hz), target: 2 + 2 * i }, kind));
            passes.push((Pass { bind: bind(&levels[i][1], vt), target: 1 + 2 * i }, "blur"));
        }
        let comp = Self::composite_params(bloom_strength, gamma_out);
        let composite_params = uniform_buffer(device, &comp);
        let composite_src = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite"),
            layout: single,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&scene) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: composite_params.as_entire_binding() },
            ],
        });
        let composite_levels = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("levels"),
            layout: levels_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&levels[0][0]) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&levels[1][0]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&levels[2][0]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&levels[3][0]) },
            ],
        });
        Targets { scene, levels, passes, composite_src, composite_params, composite_levels }
    }

    /// Change the glow strength; takes effect on the next render.
    pub fn set_bloom_strength(&mut self, _device: &wgpu::Device, queue: &wgpu::Queue, s: f32) {
        if s == self.bloom_strength {
            return;
        }
        self.bloom_strength = s;
        let params = Self::composite_params(s, self.gamma_out);
        queue.write_buffer(&self.targets.composite_params, 0, bytemuck::bytes_of(&params));
    }

    fn composite_params(bloom_strength: f32, gamma_out: bool) -> PassParams {
        PassParams { a: [0.0; 4], b: [BLOOM_THRESHOLD, bloom_strength, if gamma_out { 1.0 } else { 0.0 }, 0.0] }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
        self.targets = Self::build_targets(
            device,
            &self.single_layout,
            &self.levels_layout,
            &self.sampler,
            self.width,
            self.height,
            self.bloom_strength,
            self.gamma_out,
        );
    }

    fn view(&self, idx: usize) -> &wgpu::TextureView {
        if idx == 0 {
            &self.targets.scene
        } else {
            &self.targets.levels[(idx - 1) / 2][(idx - 1) % 2]
        }
    }

    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        letters: &Letters,
        offset: [f32; 2],
    ) {
        let (cells, loose) = (bytemuck::cast_slice(&letters.cells), bytemuck::cast_slice(&letters.loose));
        let loose_at = CELLS_AT + cells.len();
        let size = (loose_at + loose.len()) as u64;
        if size > self.frame.size() {
            (self.frame, self.text_bind) =
                Self::frame_buffer(device, size.next_power_of_two(), &self.text_layout, &self.atlas, &self.sampler);
        }
        let g = Globals {
            a: [self.width as f32, self.height as f32, self.cell[0], self.cell[1]],
            b: [offset[0], offset[1], self.uv_cell[0], self.uv_cell[1]],
            c: [atlas::ATLAS_COLS as f32, letters.cols.max(1) as f32, 0.0, 0.0],
        };
        if let Some(mut data) = wgpu::BufferSize::new(size).and_then(|size| queue.write_buffer_with(&self.frame, 0, size)) {
            data.slice(..size_of::<Globals>()).copy_from_slice(bytemuck::bytes_of(&g));
            data.slice(CELLS_AT..loose_at).copy_from_slice(cells);
            data.slice(loose_at..).copy_from_slice(loose);
        }

        let clear = |view| wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
        };
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("text"),
                color_attachments: &[Some(clear(&self.targets.scene))],
                ..Default::default()
            });
            let kinds = [(&self.cells_pipeline, CELLS_AT, cells.len(), letters.cells.len()), (&self.loose_pipeline, loose_at, loose.len(), letters.loose.len())];
            for (pipeline, at, bytes, count) in kinds.into_iter().filter(|k| k.3 > 0) {
                rp.set_pipeline(pipeline);
                rp.set_bind_group(0, &self.text_bind, &[]);
                rp.set_vertex_buffer(0, self.frame.slice(at as u64..(at + bytes) as u64));
                rp.draw(0..6, 0..count as u32);
            }
        }
        for (pass, kind) in &self.targets.passes {
            let pipeline = match *kind {
                "bright" => &self.bright,
                _ => &self.blur,
            };
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(kind),
                color_attachments: &[Some(clear(self.view(pass.target)))],
                ..Default::default()
            });
            rp.set_pipeline(pipeline);
            rp.set_bind_group(0, &pass.bind, &[]);
            rp.draw(0..3, 0..1);
        }
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(clear(target))],
                ..Default::default()
            });
            rp.set_pipeline(&self.composite);
            rp.set_bind_group(0, &self.targets.composite_src, &[]);
            rp.set_bind_group(1, &self.targets.composite_levels, &[]);
            rp.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT: &[u8] = include_bytes!("../../assets/DejaVuSansMono.ttf");

    fn headless() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
    }

    /// Render `inst` into a fresh w x h Rgba8Unorm texture and read it back.
    fn draw(device: &wgpu::Device, queue: &wgpu::Queue, r: &mut Renderer, w: u32, h: u32, letters: &Letters) -> Vec<u8> {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        r.render(device, queue, &tex.create_view(&Default::default()), letters, [0.0, 0.0]);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (w * h * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.slice(..).get_mapped_range().unwrap().to_vec();
        data
    }

    #[test]
    fn bloom_strength_changes_halo() {
        let Some((device, queue)) = headless() else {
            eprintln!("no GPU adapter, skipping");
            return;
        };
        let (w, h) = (256u32, 128u32);
        let atlas = Atlas::build(FONT, atlas::BRAILLE_FONT, 12, 20);
        let mut r = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, w, h, &atlas, 0.0);
        let inst = Letters { loose: vec![Instance::new([100.0, 50.0], [255; 3], 1.0, b'@' as u16)], ..Default::default() };
        let at = |d: &Vec<u8>| d[((60 * w + 122) * 4) as usize];
        let off = draw(&device, &queue, &mut r, w, h, &inst);
        r.set_bloom_strength(&device, &queue, 2.0);
        let on = draw(&device, &queue, &mut r, w, h, &inst);
        assert!(at(&on) > at(&off) + 5, "halo {} vs {}", at(&on), at(&off));
    }

    #[test]
    fn renders_braille_offscreen() {
        let Some((device, queue)) = headless() else {
            eprintln!("no GPU adapter, skipping");
            return;
        };
        let (w, h) = (64u32, 64u32);
        let atlas = Atlas::build(FONT, atlas::BRAILLE_FONT, 12, 20);
        let mut r = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, w, h, &atlas, 0.0);
        let ink = |glyph: u16, r: &mut Renderer| {
            let inst = Letters { loose: vec![Instance::new([20.0, 20.0], [255; 3], 1.0, glyph)], ..Default::default() };
            draw(&device, &queue, r, w, h, &inst).chunks(4).flat_map(|p| p[..3].to_vec()).max().unwrap()
        };
        assert!(ink(0x28FF, &mut r) > 200, "full braille pattern drew nothing");
        assert!(ink(0x2800, &mut r) < 10, "blank braille pattern drew ink");
    }

    #[test]
    fn grid_letters_draw_like_loose_ones() {
        let Some((device, queue)) = headless() else {
            eprintln!("no GPU adapter, skipping");
            return;
        };
        let (w, h) = (256u32, 128u32);
        let atlas = Atlas::build(FONT, atlas::BRAILLE_FONT, 12, 20);
        let mut r = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, w, h, &atlas, 0.8);
        // Column 3 of row 2 in a grid 7 wide, narrower than the screen.
        let mut cells = vec![CellLetter { rgb: [255; 4], glyph: b'#' as u16, alpha: 0 }; 28];
        cells[17] = CellLetter { rgb: [200, 90, 30, 0], glyph: b'@' as u16, alpha: 40000 };
        let loose = Instance { pos: [36.0, 40.0], rgb: [200, 90, 30, 0], glyph: b'@' as u16, alpha: 40000 };
        let grid = draw(&device, &queue, &mut r, w, h, &Letters { cells, cols: 7, loose: vec![] });
        let free = draw(&device, &queue, &mut r, w, h, &Letters { loose: vec![loose], ..Default::default() });
        assert!(free.chunks(4).any(|p| p[0] > 50), "nothing drawn");
        assert!(grid == free);
        // More letters than the buffer first holds.
        let many = Letters { loose: vec![loose; 40_000], ..Default::default() };
        assert!(draw(&device, &queue, &mut r, w, h, &many).chunks(4).any(|p| p[0] > 50));
    }

    #[test]
    fn bloom_strength_keeps_targets() {
        let Some((device, queue)) = headless() else {
            eprintln!("no GPU adapter, skipping");
            return;
        };
        let atlas = Atlas::build(FONT, atlas::BRAILLE_FONT, 12, 20);
        let mut r = Renderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm, 256, 128, &atlas, 0.0);
        let before = r.targets.scene.clone();
        r.set_bloom_strength(&device, &queue, 1.5);
        assert!(r.targets.scene == before, "glow change reallocated the bloom targets");
    }

    #[test]
    fn renders_glyph_offscreen() {
        let Some((device, queue)) = headless() else {
            eprintln!("no GPU adapter, skipping");
            return;
        };
        let (w, h) = (256u32, 128u32);
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let atlas = Atlas::build(FONT, atlas::BRAILLE_FONT, 12, 20);
        let mut r = Renderer::new(&device, &queue, fmt, w, h, &atlas, 0.8);
        let inst = Letters { loose: vec![Instance::new([100.0, 50.0], [255; 3], 1.0, b'@' as u16)], ..Default::default() };
        r.render(&device, &queue, &view, &inst, [0.0, 0.0]);

        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (w * h * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.slice(..).get_mapped_range().unwrap().to_vec();
        let px = |x: u32, y: u32| &data[((y * w + x) * 4) as usize..((y * w + x) * 4 + 3) as usize];
        let mut best = 0u8;
        for y in 52..68 {
            for x in 100..112 {
                best = best.max(*px(x, y).iter().max().unwrap());
            }
        }
        assert!(best > 200, "glyph max {best}");
        assert_eq!(px(5, 5), &[0, 0, 0]);
    }
}
