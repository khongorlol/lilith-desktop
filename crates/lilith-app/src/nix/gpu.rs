//! wgpu renderer for Linux (Vulkan, else OpenGL) and macOS (Metal): the same Spine draw as gfx.rs (premultiplied
//! two-colour tint, four blend modes, BC3 pages when the GPU takes them), then the CPU-drawn overlay (bubble, sparks,
//! bar, cards) as one premultiplied quad. Without a surface it draws into a texture (headless tests, --snap).
use rusty_spine::{controller::SkeletonCombinedRenderable, BlendMode};

const WGSL: &str = r#"
struct Cam { xf: vec4<f32> };   // x' = (x - xf.x) * xf.z, y' = (y - xf.y) * xf.w
@group(0) @binding(0) var<uniform> cam: Cam;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var smp: sampler;
@group(1) @binding(2) var<uniform> uvs: vec4<f32>;   // padded BC pages: uv * uvs.xy
struct VO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) light: vec4<f32>, @location(2) dark: vec4<f32> };
@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) light: vec4<f32>, @location(3) dark: vec4<f32>) -> VO {
  var o: VO;
  o.pos = vec4<f32>((pos.x - cam.xf.x) * cam.xf.z, (pos.y - cam.xf.y) * cam.xf.w, 0.0, 1.0);
  o.uv = uv * uvs.xy; o.light = light; o.dark = dark;
  return o;
}
@fragment fn fs(i: VO) -> @location(0) vec4<f32> {
  let t = textureSample(tex, smp, i.uv);   // premultiplied
  let a = t.a * i.light.a;
  let rgb = ((t.a - 1.0) * i.dark.a + 1.0 - t.rgb) * i.dark.rgb + t.rgb * i.light.rgb;   // Spine two-colour tint, PMA
  return vec4<f32>(rgb, a);
}
struct QO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn qvs(@builtin(vertex_index) k: u32) -> QO {
  let p = vec2<f32>(f32((k << 1u) & 2u), f32(k & 2u));
  var o: QO;
  o.pos = vec4<f32>(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
  o.uv = p;
  return o;
}
@fragment fn qfs(i: QO) -> @location(0) vec4<f32> { return textureSample(tex, smp, i.uv); }
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex { pos: [f32; 2], uv: [f32; 2], light: [f32; 4], dark: [f32; 4] }

pub struct Gfx {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    offscreen: Option<wgpu::Texture>,   // headless target
    pipes: [wgpu::RenderPipeline; 4],
    quad: wgpu::RenderPipeline,
    cam_buf: wgpu::Buffer,
    cam_bg: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    textures: Vec<Option<wgpu::BindGroup>>,
    bc: bool,
    overlay: Option<(wgpu::Texture, wgpu::BindGroup, u32, u32)>,
    frame: Option<(Option<wgpu::SurfaceTexture>, wgpu::TextureView, wgpu::CommandEncoder)>,
    pub size: (u32, u32),
    pub info: String,
}

fn blend(src: wgpu::BlendFactor, dst: wgpu::BlendFactor) -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation: wgpu::BlendOperation::Add },
        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
    }
}

impl Gfx {
    /// surface: None draws into a texture (tests). The surface goes back to `put_back` when the Gfx is dropped.
    pub fn new(instance: &wgpu::Instance, surface: Option<wgpu::Surface<'static>>, w: u32, h: u32) -> Result<Gfx, String> {
        // a GPU whose swap chain can be see-through (some Vulkan drivers on X11 only offer opaque: then OpenGL)
        let see_through = |a: &wgpu::Adapter| surface.as_ref().is_none_or(|s| a.is_surface_supported(s) && s.get_capabilities(a).alpha_modes.iter().any(|m| *m != wgpu::CompositeAlphaMode::Opaque));
        let mut all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        all.sort_by_key(|a| { let i = a.get_info(); (i.device_type == wgpu::DeviceType::Cpu, i.backend != wgpu::Backend::Vulkan && i.backend != wgpu::Backend::Metal) });
        let adapter = match all.into_iter().find(see_through) {
            Some(a) => a,
            None => pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower, compatible_surface: surface.as_ref(), force_fallback_adapter: false, apply_limit_buckets: false,
            })).map_err(|e| format!("no GPU adapter: {e}"))?,
        };
        let ai = adapter.get_info();
        let bc = adapter.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("lilith"), required_features: if bc { wgpu::Features::TEXTURE_COMPRESSION_BC } else { wgpu::Features::empty() },
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()), ..Default::default()
        })).map_err(|e| format!("GPU device: {e}"))?;
        let mut format = wgpu::TextureFormat::Rgba8Unorm;
        let mut alpha = wgpu::CompositeAlphaMode::Opaque;
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if let Some(s) = &surface {
            let caps = s.get_capabilities(&adapter);
            // gfx.rs blends in UNORM (gamma) space: same here, so she looks the same on every platform
            format = caps.formats.iter().copied().find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm)).unwrap_or(caps.formats[0]);
            use wgpu::CompositeAlphaMode as A;
            alpha = [A::PreMultiplied, A::PostMultiplied, A::Inherit].into_iter().find(|m| caps.alpha_modes.contains(m)).unwrap_or(caps.alpha_modes[0]);
            if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) { usage |= wgpu::TextureUsages::COPY_SRC; }
        } else { usage |= wgpu::TextureUsages::COPY_SRC; }
        let info = format!("{} ({:?}, {:?}), alpha {alpha:?}, BC3 {}", ai.name, ai.backend, ai.device_type, if bc { "yes" } else { "no (decoded)" });
        let config = wgpu::SurfaceConfiguration { usage, format, width: w.max(1), height: h.max(1), present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 1, alpha_mode: alpha, view_formats: vec![], color_space: Default::default() };
        if let Some(s) = &surface { s.configure(&device, &config); }

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(WGSL.into()) });
        let uni = |vis| wgpu::BindGroupLayoutEntry { binding: 0, visibility: vis, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None };
        let cam_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[uni(wgpu::ShaderStages::VERTEX)] });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            wgpu::BindGroupLayoutEntry { binding: 2, ..uni(wgpu::ShaderStages::VERTEX) },
        ] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&cam_layout), Some(&tex_layout)], immediate_size: 0 });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4];
        let vbuf = [Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })];
        let pipe = |b: wgpu::BlendState, vs: &str, fs: &str, quad: bool| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(),
                buffers: if quad { &[] } else { &vbuf } },
            primitive: wgpu::PrimitiveState::default(), depth_stencil: None, multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(b), write_mask: wgpu::ColorWrites::ALL })] }),
            multiview_mask: None, cache: None,
        });
        use wgpu::BlendFactor as F;
        let pipes = [
            pipe(blend(F::One, F::OneMinusSrcAlpha), "vs", "fs", false),   // normal (PMA)
            pipe(blend(F::One, F::One), "vs", "fs", false),                // additive
            pipe(blend(F::Dst, F::OneMinusSrcAlpha), "vs", "fs", false),   // multiply
            pipe(blend(F::One, F::OneMinusSrc), "vs", "fs", false),        // screen
        ];
        let quad = pipe(blend(F::One, F::OneMinusSrcAlpha), "qvs", "qfs", true);
        let buf = |size: u64, usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let cam_buf = buf(16, wgpu::BufferUsages::UNIFORM);
        let cam_bg = device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &cam_layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: cam_buf.as_entire_binding() }] });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear, ..Default::default() });
        let vbuf = buf(64 * 1024 * std::mem::size_of::<Vertex>() as u64, wgpu::BufferUsages::VERTEX);
        let ibuf = buf(128 * 1024 * 2, wgpu::BufferUsages::INDEX);
        let offscreen = surface.is_none().then(|| Self::target(&device, format, w, h));
        Ok(Gfx { device, queue, surface, config, offscreen, pipes, quad, cam_buf, cam_bg, tex_layout, sampler, vbuf, ibuf, textures: vec![], bc, overlay: None, frame: None, size: (w, h), info })
    }

    fn target(device: &wgpu::Device, format: wgpu::TextureFormat, w: u32, h: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[], texture_binding_view_dimension: None })
    }

    /// The surface, back to whoever starts the next Gfx (a reload).
    pub fn take_surface(&mut self) -> Option<wgpu::Surface<'static>> { self.frame = None; self.surface.take() }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<(), String> {
        if (w, h) == self.size || w == 0 || h == 0 { return Ok(()); }
        self.size = (w, h);
        (self.config.width, self.config.height) = (w, h);
        if let Some(s) = &self.surface { s.configure(&self.device, &self.config); }
        if self.offscreen.is_some() { self.offscreen = Some(Self::target(&self.device, self.config.format, w, h)); }
        Ok(())
    }

    fn bind(&self, view: &wgpu::TextureView, uvs: [f32; 2]) -> wgpu::BindGroup {
        use wgpu::util::DeviceExt;
        let u = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: bytemuck::cast_slice(&[uvs[0], uvs[1], 0.0, 0.0]), usage: wgpu::BufferUsages::UNIFORM });
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.tex_layout, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            wgpu::BindGroupEntry { binding: 2, resource: u.as_entire_binding() },
        ] })
    }

    fn upload(&mut self, slot: usize, format: wgpu::TextureFormat, w: u32, h: u32, levels: &[Vec<u8>], uvs: [f32; 2]) {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: levels.len() as u32, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[], texture_binding_view_dimension: None });
        let bc = format == wgpu::TextureFormat::Bc3RgbaUnorm;
        for (l, data) in levels.iter().enumerate() {
            let (lw, lh) = ((w >> l).max(1), (h >> l).max(1));
            let (bw, bh) = if bc { (lw.div_ceil(4) * 4, lh.div_ceil(4) * 4) } else { (lw, lh) };
            let row = if bc { bw / 4 * 16 } else { lw * 4 };
            self.queue.write_texture(wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: l as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }, data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None }, wgpu::Extent3d { width: bw, height: bh, depth_or_array_layers: 1 });
        }
        let view = tex.create_view(&Default::default());
        let bg = self.bind(&view, uvs);
        if self.textures.len() <= slot { self.textures.resize(slot + 1, None); }
        self.textures[slot] = Some(bg);
    }

    /// Premultiplied RGBA with a CPU mip chain (rig::half, exact for PMA).
    pub fn set_texture(&mut self, slot: usize, w: u32, h: u32, rgba: &mut [u8]) -> Result<(), String> {
        let mut levels = vec![rgba.to_vec()];
        let (mut cw, mut ch) = (w, h);
        while cw > 1 || ch > 1 { let (n, nw, nh) = crate::rig::half(levels.last().unwrap(), cw, ch); levels.push(n); (cw, ch) = (nw, nh); }
        self.upload(slot, wgpu::TextureFormat::Rgba8Unorm, w, h, &levels, [1.0, 1.0]);
        Ok(())
    }

    /// A BC3 mip chain; decoded to RGBA on GPUs without BC textures.
    pub fn set_texture_bc3(&mut self, slot: usize, p: &crate::rig::Bc3Page) -> Result<(), String> {
        if self.bc { self.upload(slot, wgpu::TextureFormat::Bc3RgbaUnorm, p.w, p.h, &p.levels, p.uv_scale); return Ok(()); }
        let levels: Vec<Vec<u8>> = p.levels.iter().enumerate().map(|(l, data)| {
            let (lw, lh) = ((p.w >> l).max(1) as usize, (p.h >> l).max(1) as usize);
            let (bw, bh) = (lw.div_ceil(4) * 4, lh.div_ceil(4) * 4);
            let mut full = vec![0u8; bw * bh * 4];
            texpresso::Format::Bc3.decompress(data, bw, bh, &mut full);
            if (bw, bh) == (lw, lh) { return full; }
            (0..lh).flat_map(|y| full[y * bw * 4..][..lw * 4].to_vec()).collect()
        }).collect();
        self.upload(slot, wgpu::TextureFormat::Rgba8Unorm, p.w, p.h, &levels, p.uv_scale);
        Ok(())
    }

    fn begin(&mut self) -> Result<(), String> {
        if self.frame.is_some() { return Ok(()); }
        let enc = self.device.create_command_encoder(&Default::default());
        let (st, view) = match &self.surface {
            Some(s) => {
                use wgpu::CurrentSurfaceTexture as C;
                let st = match s.get_current_texture() {
                    C::Success(t) | C::Suboptimal(t) => t,
                    C::Outdated | C::Lost => { s.configure(&self.device, &self.config); match s.get_current_texture() { C::Success(t) | C::Suboptimal(t) => t, _ => return Err("surface lost".into()) } }
                    // hidden / occluded (macOS: another Space, a minimized or covered window) or a slow compositor:
                    // draw this frame into a scratch target and show nothing; not an error (it ended the app before)
                    _ => {
                        std::thread::sleep(std::time::Duration::from_millis(16));
                        let t = Self::target(&self.device, self.config.format, self.size.0, self.size.1);
                        let v = t.create_view(&Default::default());
                        self.frame = Some((None, v, enc));
                        return Ok(());
                    }
                };
                let v = st.texture.create_view(&Default::default());
                (Some(st), v)
            }
            None => (None, self.offscreen.as_ref().unwrap().create_view(&Default::default())),
        };
        self.frame = Some((st, view, enc));
        Ok(())
    }

    /// Clear to transparent and draw her. cam: (units per px, centre x, centre y) from Rig::camera.
    pub fn draw(&mut self, rs: &[SkeletonCombinedRenderable], cam: (f64, f64, f64), alpha: f32) -> Result<(), String> {
        self.begin()?;
        let (w, h) = self.size;
        let mut verts: Vec<Vertex> = Vec::with_capacity(rs.iter().map(|r| r.vertices.len()).sum());
        for r in rs { for i in 0..r.vertices.len() {
            let (l, d) = (r.colors[i], r.dark_colors[i]);   // premultiplied: a fade scales every channel
            verts.push(Vertex { pos: r.vertices[i], uv: r.uvs[i], light: l.map(|c| c * alpha), dark: [d[0] * alpha, d[1] * alpha, d[2] * alpha, d[3]] });
        } }
        let mut idx: Vec<u16> = rs.iter().flat_map(|r| r.indices.iter().copied()).collect();
        if idx.len() % 2 == 1 { idx.push(0); }   // writes are 4-byte aligned
        let vbytes: &[u8] = bytemuck::cast_slice(&verts);
        let ibytes: &[u8] = bytemuck::cast_slice(&idx);
        let grow = |b: &mut wgpu::Buffer, need: usize, usage| if need as u64 > b.size() {
            *b = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (need as u64).next_power_of_two(), usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        };
        grow(&mut self.vbuf, vbytes.len(), wgpu::BufferUsages::VERTEX);
        grow(&mut self.ibuf, ibytes.len(), wgpu::BufferUsages::INDEX);
        if !vbytes.is_empty() { self.queue.write_buffer(&self.vbuf, 0, vbytes); }
        if !ibytes.is_empty() { self.queue.write_buffer(&self.ibuf, 0, ibytes); }
        let (zoom, cx, cy) = cam;
        let xf = [cx as f32, cy as f32, (2.0 / (zoom * w as f64)) as f32, (2.0 / (zoom * h as f64)) as f32];
        self.queue.write_buffer(&self.cam_buf, 0, bytemuck::cast_slice(&xf));
        let (_, view, enc) = self.frame.as_mut().unwrap();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })], ..Default::default() });
        if !verts.is_empty() {
            pass.set_bind_group(0, &self.cam_bg, &[]);
            pass.set_vertex_buffer(0, self.vbuf.slice(..));
            pass.set_index_buffer(self.ibuf.slice(..), wgpu::IndexFormat::Uint16);
            let (mut vbase, mut ibase) = (0i32, 0u32);
            for r in rs {
                let tex = r.attachment_renderer_object.and_then(|o| self.textures.get(unsafe { *(o as *const usize) })).and_then(Option::as_ref);
                if let Some(bg) = tex {
                    let b = match r.blend_mode { BlendMode::Normal => 0, BlendMode::Additive => 1, BlendMode::Multiply => 2, BlendMode::Screen => 3 };
                    pass.set_pipeline(&self.pipes[b]);
                    pass.set_bind_group(1, bg, &[]);
                    pass.draw_indexed(ibase..ibase + r.indices.len() as u32, vbase, 0..1);
                }
                vbase += r.vertices.len() as i32;
                ibase += r.indices.len() as u32;
            }
        }
        Ok(())
    }

    /// The CPU overlay (premultiplied RGBA, window size) over her.
    pub fn overlay(&mut self, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
        self.begin()?;
        if self.overlay.as_ref().is_none_or(|o| (o.2, o.3) != (w, h)) {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
                dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[], texture_binding_view_dimension: None });
            let bg = self.bind(&tex.create_view(&Default::default()), [1.0, 1.0]);
            self.overlay = Some((tex, bg, w, h));
        }
        let (tex, bg, _, _) = self.overlay.as_ref().unwrap();
        self.queue.write_texture(wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }, rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        let (_, view, enc) = self.frame.as_mut().unwrap();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })], ..Default::default() });
        pass.set_pipeline(&self.quad);
        pass.set_bind_group(0, &self.cam_bg, &[]);
        pass.set_bind_group(1, bg, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    /// Submit and show (Fifo: waits for vsync).
    pub fn present(&mut self) -> Result<(), String> {
        let Some((st, _, enc)) = self.frame.take() else { return Ok(()) };
        self.queue.submit([enc.finish()]);
        if let Some(st) = st { self.queue.present(st); }
        Ok(())
    }

    /// Test aid: the last drawn frame (headless, or a surface that allows copies) as a straight-alpha RGBA PNG.
    pub fn snapshot(&mut self, path: &std::path::Path) -> Result<(), String> {
        let px = self.read_back()?;
        let (w, h) = self.size;
        let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header().and_then(|mut wr| wr.write_image_data(&px)).map_err(|e| e.to_string())
    }

    /// Draw into the offscreen target and read it back unpremultiplied (headless only).
    pub fn read_back(&mut self) -> Result<Vec<u8>, String> {
        let tex = self.offscreen.as_ref().ok_or("snapshot needs the headless target")?;
        let (w, h) = self.size;
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(tex.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        self.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        let data = slice.get_mapped_range().map_err(|e| format!("map: {e:?}"))?;
        let bgra = matches!(self.config.format, wgpu::TextureFormat::Bgra8Unorm);
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            for p in data[y * row as usize..][..w as usize * 4].chunks_exact(4) {
                let a = p[3] as f32 / 255.0;
                let un = |c: u8| if a > 0.0 { (c as f32 / a).min(255.0) as u8 } else { 0 };
                let (r, b) = if bgra { (p[2], p[0]) } else { (p[0], p[2]) };
                px.extend([un(r), un(p[1]), un(b), p[3]]);
            }
        }
        Ok(px)
    }
}

