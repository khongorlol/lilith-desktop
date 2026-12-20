//! Direct3D 11 + DirectComposition: a premultiplied-alpha flip swap chain on a WS_EX_NOREDIRECTIONBITMAP window,
//! so she composites with true per-pixel transparency and no GDI redirection surface. One draw per Spine batch.
use rusty_spine::{controller::SkeletonCombinedRenderable, BlendMode};
use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_numerics::{Matrix3x2, Vector2};

const HLSL: &str = r#"
cbuffer Cam : register(b0) { float4 xf; float4 uvs; };   // x' = (x - xf.x) * xf.z, y' = (y - xf.y) * xf.w; uv * uvs.xy (padded BC pages)
struct VI { float2 pos : POSITION; float2 uv : TEXCOORD0; float4 light : COLOR0; float4 dark : COLOR1; };
struct VO { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 light : COLOR0; float4 dark : COLOR1; };
VO vs(VI i) { VO o; o.pos = float4((i.pos.x - xf.x) * xf.z, (i.pos.y - xf.y) * xf.w, 0, 1); o.uv = i.uv * uvs.xy; o.light = i.light; o.dark = i.dark; return o; }
Texture2D tex : register(t0); SamplerState smp : register(s0);
float4 ps(VO i) : SV_TARGET {
  float4 t = tex.Sample(smp, i.uv);   // premultiplied
  float a = t.a * i.light.a;
  float3 rgb = ((t.a - 1.0) * i.dark.a + 1.0 - t.rgb) * i.dark.rgb + t.rgb * i.light.rgb;   // Spine two-colour tint, PMA
  return float4(rgb, a);   // light/dark arrive premultiplied (CombinedDrawer, pma)
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct Vertex { pos: [f32; 2], uv: [f32; 2], light: [f32; 4], dark: [f32; 4] }

pub struct Gfx {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap: IDXGISwapChain1,
    rtv: Option<ID3D11RenderTargetView>,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    cbuf: ID3D11Buffer,
    vbuf: ID3D11Buffer,
    ibuf: ID3D11Buffer,
    vcap: usize,
    icap: usize,
    blends: [ID3D11BlendState; 4],
    sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState,
    textures: Vec<Option<(ID3D11ShaderResourceView, [f32; 2])>>,
    pub size: (u32, u32),
    buf: (u32, u32),   // the swap chain's buffers; size is the part drawn (the window), so most resizes allocate nothing
    d2d: ID2D1DeviceContext,
    d2d_target: Option<ID2D1Bitmap1>,
    dwrite: IDWriteFactory,
    fonts: Option<(f32, IDWriteTextFormat, IDWriteTextFormat)>,   // size, bubble text, chips (smaller)
}

/// The speech bubble as pet.js styles it: white, rounded, a dark offset shadow, ink text, centred over her head.
/// One sparkle this frame (index.html .spk / .spk.dot): centre px, size px, rotation deg, opacity.
pub struct Spark { pub x: f32, pub y: f32, pub size: f32, pub rot: f32, pub opacity: f32, pub dot: bool }

pub struct Bubble<'a> { pub text: &'a str, pub bottom: f32, pub opacity: f32, pub dpi: f32, pub chips: &'a [&'a str], pub action: bool, pub scroll: f32 }

/// Where the bubble and its chips landed (window px: left, top, right, bottom), for clicks.
#[derive(Clone, Debug, Default)]
/// Chips scrolled out of view are `[0.0; 4]`; max_scroll > 0 means the chip list scrolls (px), row is one row's step.
pub struct BubbleHit { pub rect: [f32; 4], pub chips: Vec<[f32; 4]>, pub max_scroll: f32, pub row: f32 }

fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let mut code = None;
    let mut err = None;
    let r = unsafe { D3DCompile(HLSL.as_ptr() as _, HLSL.len(), None, None, None, entry, target, 0, 0, &mut code, Some(&mut err)) };
    if let Err(e) = r {
        if let Some(err) = err {
            let msg = unsafe { std::slice::from_raw_parts(err.GetBufferPointer() as *const u8, err.GetBufferSize()) };
            eprintln!("shader: {}", String::from_utf8_lossy(msg));
        }
        return Err(e);
    }
    Ok(code.unwrap())
}
fn blob(b: &ID3DBlob) -> &[u8] { unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) } }

fn blend(device: &ID3D11Device, src: D3D11_BLEND, dst: D3D11_BLEND) -> Result<ID3D11BlendState> {
    let mut d = D3D11_BLEND_DESC::default();
    d.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(), SrcBlend: src, DestBlend: dst, BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut s = None;
    unsafe { device.CreateBlendState(&d, Some(&mut s))? };
    Ok(s.unwrap())
}

fn buffer(device: &ID3D11Device, bytes: usize, bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer> {
    let d = D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: bind.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
    let mut b = None;
    unsafe { device.CreateBuffer(&d, None, Some(&mut b))? };
    Ok(b.unwrap())
}

fn monitor_adapter(factory: &IDXGIFactory2, hwnd: HWND) -> Option<IDXGIAdapter> {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    for i in 0.. {
        let a = unsafe { factory.EnumAdapters(i) }.ok()?;
        for j in 0.. {
            let Ok(o) = (unsafe { a.EnumOutputs(j) }) else { break };
            if unsafe { o.GetDesc() }.is_ok_and(|d| d.Monitor == mon) { return Some(a); }
        }
    }
    None
}

impl Gfx {
    pub fn new(hwnd: HWND, w: u32, h: u32) -> Result<Gfx> {
        let mut device = None;
        let mut ctx = None;
        let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
        // Render on the GPU that drives her monitor: no cross-adapter copy every frame, and textures stay in that GPU's memory.
        let adapter = monitor_adapter(&factory, hwnd);
        let driver = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
        if let Some(a) = &adapter {
            let d = unsafe { a.GetDesc()? };
            let n = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
            crate::win::log_line(&format!("adapter {} ({} MB dedicated)", String::from_utf16_lossy(&d.Description[..n]), d.DedicatedVideoMemory / 1048576));
        }
        unsafe {
            D3D11CreateDevice(adapter.as_ref(), driver, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0]),
                D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
        }
        let (device, ctx) = (device.unwrap(), ctx.unwrap());
        let dxgi: IDXGIDevice = device.cast()?;
        // one frame queued, not three: a frame shows at the next refresh, so a resize's SetWindowPos (made right before
        // that present) and its frame reach the same composition, and a drag lags one frame less
        unsafe { dxgi.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(1)?; }
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w, Height: h, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, Scaling: DXGI_SCALING_STRETCH, ..Default::default()
        };
        let swap = unsafe { factory.CreateSwapChainForComposition(&device, &desc, None)? };
        let dcomp: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi)? };
        let target = unsafe { dcomp.CreateTargetForHwnd(hwnd, true)? };
        let visual = unsafe { dcomp.CreateVisual()? };
        unsafe { visual.SetContent(&swap)?; target.SetRoot(&visual)?; dcomp.Commit()?; }

        let vsb = compile(s!("vs"), s!("vs_4_0"))?;
        let psb = compile(s!("ps"), s!("ps_4_0"))?;
        let (mut vs, mut ps, mut layout) = (None, None, None);
        let el = |name: PCSTR, idx: u32, fmt: DXGI_FORMAT, off: u32| D3D11_INPUT_ELEMENT_DESC { SemanticName: name, SemanticIndex: idx, Format: fmt, InputSlot: 0, AlignedByteOffset: off, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 };
        let elems = [el(s!("POSITION"), 0, DXGI_FORMAT_R32G32_FLOAT, 0), el(s!("TEXCOORD"), 0, DXGI_FORMAT_R32G32_FLOAT, 8),
            el(s!("COLOR"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 16), el(s!("COLOR"), 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 32)];
        unsafe {
            device.CreateVertexShader(blob(&vsb), None, Some(&mut vs))?;
            device.CreatePixelShader(blob(&psb), None, Some(&mut ps))?;
            device.CreateInputLayout(&elems, blob(&vsb), Some(&mut layout))?;
        }
        let cbuf = buffer(&device, 32, D3D11_BIND_CONSTANT_BUFFER)?;
        let (vcap, icap) = (64 * 1024, 128 * 1024);
        let vbuf = buffer(&device, vcap * std::mem::size_of::<Vertex>(), D3D11_BIND_VERTEX_BUFFER)?;
        let ibuf = buffer(&device, icap * 2, D3D11_BIND_INDEX_BUFFER)?;
        let blends = [
            blend(&device, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA)?,        // normal (PMA)
            blend(&device, D3D11_BLEND_ONE, D3D11_BLEND_ONE)?,                  // additive
            blend(&device, D3D11_BLEND_DEST_COLOR, D3D11_BLEND_INV_SRC_ALPHA)?, // multiply
            blend(&device, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_COLOR)?,        // screen
        ];
        let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
        let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
        let (mut sampler, mut raster) = (None, None);
        unsafe { device.CreateSamplerState(&sd, Some(&mut sampler))?; device.CreateRasterizerState(&rd, Some(&mut raster))?; }
        let d2d = unsafe { D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mut g = Gfx { device, ctx, swap, rtv: None, _dcomp: dcomp, _target: target, _visual: visual, vs: vs.unwrap(), ps: ps.unwrap(), layout: layout.unwrap(),
            cbuf, vbuf, ibuf, vcap, icap, blends, sampler: sampler.unwrap(), raster: raster.unwrap(), textures: vec![], size: (w, h), buf: (w, h),
            d2d, d2d_target: None, dwrite, fonts: None };
        g.make_rtv()?;
        Ok(g)
    }

    fn make_rtv(&mut self) -> Result<()> {
        let back: ID3D11Texture2D = unsafe { self.swap.GetBuffer(0)? };
        let mut rtv = None;
        unsafe { self.device.CreateRenderTargetView(&back, None, Some(&mut rtv))? };
        self.rtv = rtv;
        Ok(())
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if (w, h) == self.size || w == 0 || h == 0 { return Ok(()); }
        if w > self.buf.0 || h > self.buf.1 {   // ResizeBuffers flushes the GPU (a dropped frame): only when it must grow
            let b = (w.max(self.buf.0), h.max(self.buf.1));
            self.rtv = None;
            self.d2d_target = None;
            unsafe { self.d2d.SetTarget(None); self.ctx.ClearState(); self.swap.ResizeBuffers(0, b.0, b.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?; }
            self.buf = b;
            self.make_rtv()?;
        }
        // no SetSourceSize: DComp stretched a smaller source region over the whole buffer (observed at 884x798 in a
        // 1920x1032 buffer). She draws in the top-left w x h, the rest is cleared, and the window clips the visual.
        self.size = (w, h);
        Ok(())
    }
    /// Buffers big enough for any window up to w x h (the work area): later resizes only change the shown part.
    pub fn reserve(&mut self, w: u32, h: u32) -> Result<()> {
        let keep = self.size;
        self.size = (0, 0);
        self.resize(w.max(keep.0), h.max(keep.1))?;
        self.resize(keep.0, keep.1)
    }

    /// Upload premultiplied RGBA (converted to BGRA in place) with a full mip chain generated on the GPU.
    pub fn set_texture(&mut self, slot: usize, w: u32, h: u32, rgba: &mut [u8]) -> Result<()> {
        for p in rgba.as_chunks_mut::<4>().0 { p.swap(0, 2); }
        let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 0, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, CPUAccessFlags: 0, MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 };
        let mut tex = None;
        let mut srv = None;
        unsafe {
            self.device.CreateTexture2D(&d, None, Some(&mut tex))?;
            let tex = tex.unwrap();
            self.ctx.UpdateSubresource(&tex, 0, None, rgba.as_ptr() as _, w * 4, 0);
            self.device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            self.ctx.GenerateMips(srv.as_ref().unwrap());
        }
        if self.textures.len() <= slot { self.textures.resize(slot + 1, None); }
        self.textures[slot] = srv.map(|v| (v, [1.0, 1.0]));
        Ok(())
    }

    /// Upload a BC3 mip chain (immutable, no CPU copy kept).
    pub fn set_texture_bc3(&mut self, slot: usize, p: &crate::rig::Bc3Page) -> Result<()> {
        let d = D3D11_TEXTURE2D_DESC { Width: p.w, Height: p.h, MipLevels: p.levels.len() as u32, ArraySize: 1, Format: DXGI_FORMAT_BC3_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags: 0, MiscFlags: 0 };
        let init: Vec<D3D11_SUBRESOURCE_DATA> = p.levels.iter().enumerate().map(|(l, data)| {
            let w = (p.w >> l).max(1);
            D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as _, SysMemPitch: w.div_ceil(4) * 16, SysMemSlicePitch: 0 }
        }).collect();
        let (mut tex, mut srv) = (None, None);
        unsafe {
            self.device.CreateTexture2D(&d, Some(init.as_ptr()), Some(&mut tex))?;
            self.device.CreateShaderResourceView(tex.as_ref().unwrap(), None, Some(&mut srv))?;
        }
        if self.textures.len() <= slot { self.textures.resize(slot + 1, None); }
        self.textures[slot] = srv.map(|v| (v, p.uv_scale));
        Ok(())
    }

    /// Clear to transparent and draw her. cam: (units per px, centre x, centre y) from Rig::camera.
    pub fn draw(&mut self, rs: &[SkeletonCombinedRenderable], cam: (f64, f64, f64), flip_x: bool, alpha: f32) -> Result<()> {
        let (w, h) = self.size;
        let nv: usize = rs.iter().map(|r| r.vertices.len()).sum();
        let ni: usize = rs.iter().map(|r| r.indices.len()).sum();
        if nv > self.vcap { self.vcap = nv.next_power_of_two(); self.vbuf = buffer(&self.device, self.vcap * std::mem::size_of::<Vertex>(), D3D11_BIND_VERTEX_BUFFER)?; }
        if ni > self.icap { self.icap = ni.next_power_of_two(); self.ibuf = buffer(&self.device, self.icap * 2, D3D11_BIND_INDEX_BUFFER)?; }
        unsafe {
            let ctx = &self.ctx;
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.vbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            let vdst = std::slice::from_raw_parts_mut(m.pData as *mut Vertex, nv);
            let mut k = 0;
            for r in rs { for i in 0..r.vertices.len() {
                let (l, d) = (r.colors[i], r.dark_colors[i]);   // premultiplied: a fade scales every channel
                vdst[k] = Vertex { pos: r.vertices[i], uv: r.uvs[i], light: l.map(|c| c * alpha), dark: [d[0] * alpha, d[1] * alpha, d[2] * alpha, d[3]] };
                k += 1;
            } }
            ctx.Unmap(&self.vbuf, 0);
            ctx.Map(&self.ibuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(rs.iter().flat_map(|r| r.indices.iter().copied()).collect::<Vec<u16>>().as_ptr(), m.pData as *mut u16, ni);
            ctx.Unmap(&self.ibuf, 0);
            let (zoom, cx, cy) = cam;
            let sx = 2.0 / (zoom * w as f64) * if flip_x { -1.0 } else { 1.0 };
            let xf = [cx as f32 * if flip_x { -1.0 } else { 1.0 }, cy as f32, sx as f32, (2.0 / (zoom * h as f64)) as f32];

            ctx.OMSetRenderTargets(Some(std::slice::from_ref(&self.rtv)), None);
            ctx.ClearRenderTargetView(self.rtv.as_ref().unwrap(), &[0.0; 4]);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            ctx.RSSetState(&self.raster);
            ctx.IASetInputLayout(&self.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = std::mem::size_of::<Vertex>() as u32;
            ctx.IASetVertexBuffers(0, 1, Some(&Some(self.vbuf.clone())), Some(&stride), Some(&0));
            ctx.IASetIndexBuffer(&self.ibuf, DXGI_FORMAT_R16_UINT, 0);
            ctx.VSSetShader(&self.vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cbuf.clone())]));
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            let (mut vbase, mut ibase) = (0i32, 0u32);
            let mut cur_uvs = [0f32; 2];
            for r in rs {
                let tex = r.attachment_renderer_object.and_then(|o| self.textures.get(*(o as *const usize))).and_then(Option::as_ref);
                if let Some((t, uvs)) = tex {
                    if *uvs != cur_uvs {
                        cur_uvs = *uvs;
                        ctx.Map(&self.cbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
                        std::ptr::copy_nonoverlapping([xf[0], xf[1], xf[2], xf[3], uvs[0], uvs[1], 0.0, 0.0].as_ptr(), m.pData as *mut f32, 8);
                        ctx.Unmap(&self.cbuf, 0);
                    }
                    let b = match r.blend_mode { BlendMode::Normal => 0, BlendMode::Additive => 1, BlendMode::Multiply => 2, BlendMode::Screen => 3 };
                    ctx.OMSetBlendState(&self.blends[b], None, 0xffff_ffff);
                    ctx.PSSetShaderResources(0, Some(&[Some(t.clone())]));
                    ctx.DrawIndexed(r.indices.len() as u32, ibase, vbase);
                }
                vbase += r.vertices.len() as i32;
                ibase += r.indices.len() as u32;
            }
        }
        Ok(())
    }

    fn d2d_target(&mut self) -> Result<()> {
        if self.d2d_target.is_none() {
            let surf: IDXGISurface = unsafe { self.swap.GetBuffer(0)? };
            let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() };
            self.d2d_target = Some(unsafe { self.d2d.CreateBitmapFromDxgiSurface(&surf, Some(&props))? });
        }
        Ok(())
    }

    /// The poof sparkles (pet.js poof) over this frame: 4-point stars in a white-pink-blue gradient, and soft dots.
    pub fn sparks(&mut self, list: &[Spark]) -> Result<()> {
        if list.is_empty() { return Ok(()); }
        self.d2d_target()?;
        let stop = |p: f32, r: f32, g: f32, b: f32, a: f32| D2D1_GRADIENT_STOP { position: p, color: D2D1_COLOR_F { r, g, b, a } };
        unsafe {
            let d = &self.d2d;
            let f = d.GetFactory()?;
            // unit star from the clip-path polygon, centred on 0 (size 1)
            let star = f.CreatePathGeometry()?;
            let sink = star.Open()?;
            let pts = [(50.0, 0.0), (60.0, 40.0), (100.0, 50.0), (60.0, 60.0), (50.0, 100.0), (40.0, 60.0), (0.0, 50.0), (40.0, 40.0)]
                .map(|(x, y): (f32, f32)| Vector2 { X: x / 100.0 - 0.5, Y: y / 100.0 - 0.5 });
            sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&pts[1..]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            // radial-gradient(circle, ...) reaches the farthest corner: radius sqrt(2)/2 of the box
            let grad = |stops: &[D2D1_GRADIENT_STOP]| -> Result<ID2D1RadialGradientBrush> {
                let c = d.cast::<ID2D1RenderTarget>()?.CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                d.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: 0.0, Y: 0.0 }, gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 }, radiusX: std::f32::consts::FRAC_1_SQRT_2, radiusY: std::f32::consts::FRAC_1_SQRT_2 }, None, &c)
            };
            let star_b = grad(&[stop(0.0, 1.0, 1.0, 1.0, 1.0), stop(0.35, 1.0, 1.0, 1.0, 1.0), stop(0.6, 1.0, 0.827, 0.918, 1.0), stop(1.0, 0.722, 0.827, 1.0, 1.0)])?;
            let dot_b = grad(&[stop(0.0, 1.0, 1.0, 1.0, 0.95), stop(0.25, 1.0, 1.0, 1.0, 0.95), stop(0.5, 1.0, 0.745, 0.882, 0.5), stop(0.72, 1.0, 0.745, 0.882, 0.0)])?;
            let glow_b = grad(&[stop(0.0, 1.0, 1.0, 1.0, 0.55), stop(0.7, 1.0, 1.0, 1.0, 0.0)])?;   // drop-shadow(0 0 3px #fff)
            let circle = D2D1_ELLIPSE { point: Vector2 { X: 0.0, Y: 0.0 }, radiusX: std::f32::consts::FRAC_1_SQRT_2, radiusY: std::f32::consts::FRAC_1_SQRT_2 };
            d.SetTarget(&self.d2d_target.as_ref().unwrap().cast::<ID2D1Image>()?);
            d.BeginDraw();
            for k in list {
                let m = Matrix3x2::scale(k.size, k.size) * Matrix3x2::rotation(k.rot) * Matrix3x2::translation(k.x, k.y);
                d.SetTransform(&m);
                if k.dot {
                    dot_b.SetOpacity(k.opacity);
                    d.FillEllipse(&circle, &dot_b);
                } else {
                    glow_b.SetOpacity(k.opacity);
                    d.FillEllipse(&circle, &glow_b);
                    star_b.SetOpacity(k.opacity);
                    d.FillGeometry(&star, &star_b, None);
                }
            }
            d.SetTransform(&Matrix3x2::identity());
            d.EndDraw(None, None)?;
            d.SetTarget(None);
        }
        Ok(())
    }

    /// Draw the speech bubble over this frame (after `draw`). bottom: px y its bottom edge sits at.
    pub fn bubble(&mut self, b: &Bubble) -> Result<BubbleHit> {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let size = (w / b.dpi * 0.044).clamp(10.0, 15.0) * b.dpi;   // clamp(10px, 4.4vw, 15px)
        if self.fonts.as_ref().is_none_or(|f| f.0 != size) {
            let fmt = unsafe { self.dwrite.CreateTextFormat(windows::core::w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, windows::core::w!(""))? };
            unsafe { fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, size * 1.4, size * 1.1)?; }
            let cs = (size * 0.82).max(9.0 * b.dpi);
            let chip = unsafe { self.dwrite.CreateTextFormat(windows::core::w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, cs, windows::core::w!(""))? };
            unsafe { chip.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?; }
            self.fonts = Some((size, fmt, chip));
        }
        self.d2d_target()?;
        let (_, fmt, chip_fmt) = self.fonts.as_ref().unwrap();
        let (padx, pady) = (14.0 * b.dpi, 7.0 * b.dpi);
        let text: Vec<u16> = b.text.encode_utf16().collect();
        let layout = unsafe { self.dwrite.CreateTextLayout(&text, fmt, w * 0.92 - 2.0 * padx, h * 0.45)? };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut m)? };
        // chips (dialogue.js .chips): pills under the text, wrapping, 4 px apart, 7 px below it
        let max_in = w * 0.92 - 2.0 * padx;
        let (cpx, cpy, gap) = (7.0 * b.dpi, 2.5 * b.dpi, 4.0 * b.dpi);
        let mut chip_lay = vec![];
        for c in b.chips {
            let t: Vec<u16> = c.encode_utf16().collect();
            let l = unsafe { self.dwrite.CreateTextLayout(&t, chip_fmt, max_in - 2.0 * cpx, h)? };
            let mut cm = DWRITE_TEXT_METRICS::default();
            unsafe { l.GetMetrics(&mut cm)? };
            chip_lay.push((l, cm.width + 2.0 * cpx, cm.height + 2.0 * cpy));
        }
        let mut place = vec![];   // (x, y) inside the content box
        let (mut x, mut y, mut row_h, mut chips_w) = (0.0f32, m.height + if b.chips.is_empty() { 0.0 } else { 7.0 * b.dpi }, 0.0f32, 0.0f32);
        for (_, cw, ch) in &chip_lay {
            if x > 0.0 && x + cw > max_in - 6.0 * b.dpi { x = 0.0; y += row_h + gap; row_h = 0.0; }
            place.push((x, y));
            x += cw + gap; row_h = row_h.max(*ch); chips_w = chips_w.max(x - gap);
        }
        let chips_top = m.height + 7.0 * b.dpi;
        let step = chip_lay.first().map_or(0.0, |c| c.2 + gap);
        let all_h = if chip_lay.is_empty() { 0.0 } else { y + row_h - chips_top };
        // the chip list shows at most 3 rows, and never more than fits above her head; the rest scrolls (wheel over it)
        let room = b.bottom - 4.0 * b.dpi - 2.0 * pady - chips_top;
        let view_h = all_h.min(3.0 * step - gap).min(room.max(step - gap));
        let max_scroll = (all_h - view_h).max(0.0);
        let scroll = b.scroll.clamp(0.0, max_scroll);
        let bar_w = if max_scroll > 0.0 { 6.0 * b.dpi } else { 0.0 };
        let content_h = if chip_lay.is_empty() { m.height } else { chips_top + view_h };
        let (bw, bh) = (m.width.max(chips_w + bar_w) + 2.0 * padx, (content_h + 2.0 * pady).min(h * 0.45));
        let left = ((w - bw) / 2.0).round();
        let top = (b.bottom - bh).max(4.0 * b.dpi).round();
        let col = |r: u32, a: f32| D2D1_COLOR_F { r: ((r >> 16) & 255) as f32 / 255.0, g: ((r >> 8) & 255) as f32 / 255.0, b: (r & 255) as f32 / 255.0, a };
        let mut hit = BubbleHit { rect: [left, top, left + bw, top + bh], chips: vec![], max_scroll, row: step };
        let rr = |dy: f32| D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left, top: top + dy, right: left + bw, bottom: top + bh + dy }, radiusX: 14.0 * b.dpi, radiusY: 14.0 * b.dpi };
        unsafe {
            let d = &self.d2d;
            d.SetTarget(&self.d2d_target.as_ref().unwrap().cast::<ID2D1Image>()?);
            d.BeginDraw();
            d.SetTransform(&Matrix3x2::identity());
            d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);   // ClearType needs an opaque background
            let props = D2D1_BRUSH_PROPERTIES { opacity: b.opacity, transform: Matrix3x2::identity() };
            let shadow = d.CreateSolidColorBrush(&col(0x151326, 1.0), Some(&props))?;
            let fill = d.CreateSolidColorBrush(&col(0xffffff, 1.0), Some(&props))?;
            let ink = d.CreateSolidColorBrush(&col(0x3a2f3f, 1.0), Some(&props))?;
            d.FillRoundedRectangle(&rr(3.0 * b.dpi), &shadow);
            d.FillRoundedRectangle(&rr(0.0), &fill);
            d.PushAxisAlignedClip(&D2D_RECT_F { left, top, right: left + bw, bottom: top + bh }, D2D1_ANTIALIAS_MODE_ALIASED);
            d.DrawTextLayout(Vector2 { X: left + padx, Y: top + pady }, &layout, &ink, D2D1_DRAW_TEXT_OPTIONS_NONE);
            if b.action {   // #bubble.action: a red rule along the bottom says it's clickable
                let red = d.CreateSolidColorBrush(&col(0xb5163a, 1.0), Some(&props))?;
                d.FillRectangle(&D2D_RECT_F { left, top: top + bh - 3.0 * b.dpi, right: left + bw, bottom: top + bh }, &red);
            }
            let edge = d.CreateSolidColorBrush(&col(0x171722, 1.0), Some(&props))?;
            let (vt, vb) = (top + pady + chips_top, top + pady + chips_top + view_h);
            if !chip_lay.is_empty() { d.PushAxisAlignedClip(&D2D_RECT_F { left, top: vt - 1.0, right: left + bw, bottom: vb + 1.0 }, D2D1_ANTIALIAS_MODE_ALIASED); }
            for ((l, cw, ch), (cx, cy)) in chip_lay.iter().zip(&place) {
                let r = D2D_RECT_F { left: left + padx + cx, top: top + pady + cy - scroll, right: left + padx + cx + cw, bottom: top + pady + cy + ch - scroll };
                if r.bottom <= vt || r.top >= vb { hit.chips.push([0.0; 4]); continue; }
                let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: 4.0 * b.dpi, radiusY: 4.0 * b.dpi };
                d.FillRoundedRectangle(&rr, &fill);
                d.DrawRoundedRectangle(&rr, &edge, 1.0 * b.dpi, None);
                d.DrawTextLayout(Vector2 { X: r.left + cpx, Y: r.top + cpy }, l, &ink, D2D1_DRAW_TEXT_OPTIONS_NONE);
                hit.chips.push([r.left, r.top.max(vt), r.right, r.bottom.min(vb)]);
            }
            if !chip_lay.is_empty() { d.PopAxisAlignedClip(); }
            if max_scroll > 0.0 {   // a thin scroll track and thumb at the right edge of the chip list
                let (x1, x0) = (left + bw - padx * 0.45, left + bw - padx * 0.45 - 3.0 * b.dpi);
                let track = d.CreateSolidColorBrush(&col(0x3a2f3f, 0.15), Some(&props))?;
                let th = (view_h * view_h / all_h).max(10.0 * b.dpi);
                let ty = vt + (view_h - th) * scroll / max_scroll;
                let round = |t: f32, bt: f32| D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x0, top: t, right: x1, bottom: bt }, radiusX: 1.5 * b.dpi, radiusY: 1.5 * b.dpi };
                d.FillRoundedRectangle(&round(vt, vb), &track);
                d.FillRoundedRectangle(&round(ty, ty + th), &ink);
            }
            d.PopAxisAlignedClip();
            d.EndDraw(None, None)?;
            d.SetTarget(None);
        }
        Ok(hit)
    }

    /// Present on vsync (blocks until the next vblank).
    /// Test aid: the shown part of the back buffer (premultiplied BGRA) as a straight-alpha RGBA PNG.
    pub fn snapshot(&self, path: &std::path::Path) -> std::result::Result<(), String> {
        let (w, h) = self.size;
        unsafe {
            let back: ID3D11Texture2D = self.swap.GetBuffer(0).map_err(|e| e.to_string())?;
            let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0 };
            let mut st = None;
            self.device.CreateTexture2D(&d, None, Some(&mut st)).map_err(|e| e.to_string())?;
            let st = st.unwrap();
            let bx = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
            self.ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, &back, 0, Some(&bx));
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(|e| e.to_string())?;
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                let row = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), w as usize * 4);
                for p in row.as_chunks::<4>().0 {
                    let a = p[3] as f32 / 255.0;
                    let un = |c: u8| if a > 0.0 { (c as f32 / a).min(255.0) as u8 } else { 0 };
                    px.extend([un(p[2]), un(p[1]), un(p[0]), p[3]]);
                }
            }
            self.ctx.Unmap(&st, 0);
            let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.write_header().and_then(|mut wr| wr.write_image_data(&px)).map_err(|e| e.to_string())
        }
    }

    pub fn present(&self) -> Result<()> { unsafe { self.swap.Present(1, DXGI_PRESENT(0)).ok() } }
}
