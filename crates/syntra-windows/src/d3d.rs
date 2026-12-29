use crate::{Rgba, WindowsError};
use syntra_gfx::atlas::Slot;
use syntra_gfx::render::{Color, Instance, TextureId};
use syntra_gfx::text::{Gfx, TextBackend};
use std::collections::HashMap;
use windows::Win32::Foundation::HWND;
use windows::core::{Error, Interface, Owned, HRESULT, PCSTR};
use windows::Win32::Foundation::{E_INVALIDARG, E_POINTER, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

#[cfg(test)]
mod tests;

static VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ui_vs.cso"));
static PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ui_ps.cso"));

#[repr(C)]
struct Globals {
    viewport: [f32; 2],
    mask_scale: f32,
    color_scale: f32,
}

#[derive(Clone)]
struct Gpu {
    warp: bool,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
}

pub struct D3dDevice {
    gpu: Gpu,
}

#[derive(Clone)]
pub(crate) struct Composition {
    device: IDCompositionDesktopDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
}

impl Composition {
    fn new(hwnd: windows::Win32::Foundation::HWND) -> Result<Self, WindowsError> {
        // SAFETY: The host HWND remains valid for the lifetime of the composition target.
        unsafe {
            let device: IDCompositionDesktopDevice = DCompositionCreateDevice2(None::<&windows::core::IUnknown>)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let visual = device.CreateVisual()?;
            target.SetRoot(&visual)?;
            Ok(Self { device, _target: target, visual })
        }
    }

    unsafe fn show(&self, swap: &IDXGISwapChain2) -> Result<(), WindowsError> {
        self.visual.SetContent(swap)?;
        self.device.Commit()?;
        self.device.WaitForCommitCompletion()
    }
}

pub struct D3dRenderer {
    dev: Gpu,
    present: Option<Presentation>,
    rtv: Option<ID3D11RenderTargetView>,
    instances: ID3D11Buffer,
    capacity: usize,
    globals: ID3D11Buffer,
    atlas_size: u32,
    masks: Option<AtlasPlane>,
    colors: Option<AtlasPlane>,
    previous: Option<(Color, Vec<Instance>)>,
    textures: HashMap<TextureId, ID3D11ShaderResourceView>,
    size: (u32, u32),
}

enum WindowTarget {
    Composite(Composition),
    Opaque(HWND),
}

struct Presentation {
    chain: Option<SwapChain>,
    shown: bool,
    target: WindowTarget,
}

struct SwapChain {
    waitable: Owned<HANDLE>,
    swap: IDXGISwapChain2,
}

struct AtlasPlane {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    rows: u32,
}

impl AtlasPlane {
    fn new(device: &ID3D11Device, size: u32, rows: u32, format: DXGI_FORMAT) -> Result<Self, WindowsError> {
        let (texture, view) = texture(device, (size, rows), format)?;
        Ok(Self { texture, view, rows })
    }

    fn upload(plane: &mut Option<Self>, dev: &Gpu, size: u32, format: DXGI_FORMAT, rects: &[(Slot, usize)], data: &[u8]) -> Result<(), WindowsError> {
        let Some(bottom) = rects.iter().map(|(slot, _)| slot.y.saturating_add(slot.h)).max() else {
            return Ok(());
        };
        if bottom > size {
            return Err(E_INVALIDARG.into());
        }
        let required = bottom.saturating_add(1).min(size);
        if plane.as_ref().is_none_or(|p| p.rows < required) {
            let rows = required.max(64).checked_next_power_of_two().ok_or(E_INVALIDARG)?.min(size);
            let next = Self::new(&dev.device, size, rows, format)?;
            if let Some(old) = plane {
                // SAFETY: Both textures share a width and format and the new surface has more rows.
                unsafe { dev.ctx.CopySubresourceRegion(&next.texture, 0, 0, 0, 0, &old.texture, 0, None) };
            }
            *plane = Some(next);
        }
        let plane = com_output(plane.as_ref())?;
        for &(slot, offset) in rects {
            update(&dev.ctx, &plane.texture, (size, plane.rows), slot, data.get(offset..).ok_or(E_INVALIDARG)?, if format == DXGI_FORMAT_A8_UNORM { 1 } else { 4 })?;
        }
        Ok(())
    }
}

fn texture(device: &ID3D11Device, (w, h): (u32, u32), format: DXGI_FORMAT) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView), WindowsError> {
    let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
    let (mut tex, mut srv) = (None, None);
    // SAFETY: The device owns both resources and the outputs are initialized by D3D.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut tex))?;
        let tex = com_output(tex)?;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
        Ok((tex, com_output(srv)?))
    }
}

fn upload_pitch(slot: Slot, (width, height): (u32, u32), len: usize, bytes_per_pixel: u32) -> Option<u32> {
    if slot.w == 0 || slot.h == 0 || slot.x.checked_add(slot.w)? > width || slot.y.checked_add(slot.h)? > height {
        return None;
    }
    let pitch = slot.w.checked_mul(bytes_per_pixel)?;
    ((pitch as usize).checked_mul(slot.h as usize)? <= len).then_some(pitch)
}

fn update(ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, size: (u32, u32), slot: Slot, bytes: &[u8], bytes_per_pixel: u32) -> Result<(), WindowsError> {
    let Some(pitch) = upload_pitch(slot, size, bytes.len(), bytes_per_pixel) else {
        return Err(E_INVALIDARG.into());
    };
    let b = D3D11_BOX { left: slot.x, top: slot.y, front: 0, right: slot.x + slot.w, bottom: slot.y + slot.h, back: 1 };
    // SAFETY: The checked pitch and box fit the source slice and destination texture.
    unsafe {
        ctx.UpdateSubresource(tex, 0, Some(&b), bytes.as_ptr().cast(), pitch, 0);
    }
    Ok(())
}

const SWAP_FLAGS: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;

pub(crate) fn com_output<T>(output: Option<T>) -> windows::core::Result<T> {
    output.ok_or_else(|| Error::from_hresult(E_POINTER))
}

fn create_device(driver: D3D_DRIVER_TYPE) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut ctx) = (None, None);
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    // SAFETY: The feature level array and output slots live through device creation.
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            if driver == D3D_DRIVER_TYPE_WARP { D3D11_CREATE_DEVICE_BGRA_SUPPORT } else { D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS },
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )?;
    }
    Ok((com_output(device)?, com_output(ctx)?))
}

fn buffer(device: &ID3D11Device, bytes: usize, bind: D3D11_BIND_FLAG) -> Result<ID3D11Buffer, WindowsError> {
    let width = u32::try_from(bytes).map_err(|_| Error::from_hresult(E_INVALIDARG))?;
    let desc = D3D11_BUFFER_DESC { ByteWidth: width, Usage: D3D11_USAGE_DYNAMIC, BindFlags: bind.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() };
    let mut b = None;
    // SAFETY: The buffer descriptor and output live through CreateBuffer.
    unsafe { device.CreateBuffer(&desc, None, Some(&mut b))? };
    com_output(b)
}

impl D3dDevice {
    pub fn new(warp: bool) -> Result<Self, WindowsError> {
        let (device, ctx) = create_device(if warp { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE })?;
        // SAFETY: Shader blobs and semantic names are static and all output slots are writable.
        unsafe {
            let (mut vs, mut ps, mut layout) = (None, None, None);
            device.CreateVertexShader(VS, None, Some(&mut vs))?;
            device.CreatePixelShader(PS, None, Some(&mut ps))?;
            let el = |name: &'static [u8], format: DXGI_FORMAT, offset: u32| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr()),
                SemanticIndex: 0,
                Format: format,
                InputSlot: 0,
                AlignedByteOffset: offset,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
            };
            let elements = [
                el(b"RECT\0", DXGI_FORMAT_R32G32B32A32_FLOAT, 0),
                el(b"UV\0", DXGI_FORMAT_R32G32B32A32_FLOAT, 16),
                el(b"CLIP\0", DXGI_FORMAT_R32G32B32A32_FLOAT, 32),
                el(b"COLOR\0", DXGI_FORMAT_R8G8B8A8_UNORM, 48),
                el(b"PARAMS\0", DXGI_FORMAT_R32G32_FLOAT, 52),
                el(b"KIND\0", DXGI_FORMAT_R32_UINT, 60),
            ];
            device.CreateInputLayout(&elements, VS, Some(&mut layout))?;
            let mut sampler = None;
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            device.CreateSamplerState(&sd, Some(&mut sampler))?;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&bd, Some(&mut blend))?;
            let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() };
            let mut raster = None;
            device.CreateRasterizerState(&rd, Some(&mut raster))?;
            let gpu = Gpu { warp, device, ctx, vs: com_output(vs)?, ps: com_output(ps)?, layout: com_output(layout)?, sampler: com_output(sampler)?, blend: com_output(blend)?, raster: com_output(raster)? };
            Ok(Self { gpu })
        }
    }
}

pub fn device_lost(code: HRESULT) -> bool {
    code == DXGI_ERROR_DEVICE_REMOVED || code == DXGI_ERROR_DEVICE_RESET || code == DXGI_ERROR_DEVICE_HUNG
}

impl D3dRenderer {
    fn with_target(dev: &D3dDevice, size: (u32, u32), atlas_size: u32, present: Option<Presentation>, rtv: Option<ID3D11RenderTargetView>) -> Result<Self, WindowsError> {
        let device = &dev.gpu.device;
        let capacity = 1024;
        let instances = buffer(device, capacity * size_of::<Instance>(), D3D11_BIND_VERTEX_BUFFER)?;
        let globals = buffer(device, size_of::<Globals>(), D3D11_BIND_CONSTANT_BUFFER)?;
        Ok(Self { dev: dev.gpu.clone(), present, rtv, instances, capacity, globals, atlas_size, masks: None, colors: None, previous: None, textures: HashMap::new(), size })
    }

    pub fn offscreen(dev: &D3dDevice, (w, h): (u32, u32), atlas_size: u32) -> Result<Self, WindowsError> {
        let size = (w.max(1), h.max(1));
        let target = offscreen_target(&dev.gpu.device, size)?;
        Self::with_target(dev, size, atlas_size, None, Some(target))
    }

    fn reserve_instances(&mut self, n: usize) -> Result<(), WindowsError> {
        if n > self.capacity {
            let capacity = n.checked_next_power_of_two().ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
            let bytes = capacity.checked_mul(size_of::<Instance>()).ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
            let instances = buffer(&self.dev.device, bytes, D3D11_BIND_VERTEX_BUFFER)?;
            self.instances = instances;
            self.capacity = capacity;
        }
        Ok(())
    }

    pub fn wait_for_gpu(&self) -> Result<(), WindowsError> {
        // SAFETY: The query and the flag outlive every synchronous call that uses them.
        unsafe {
            let mut query = None;
            self.dev.device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut query))?;
            let query = query.ok_or_else(|| Error::from_hresult(E_POINTER))?;
            self.dev.ctx.End(&query);
            let mut done = 0u32;
            while done == 0 {
                self.dev.ctx.GetData(&query, Some((&raw mut done).cast()), size_of::<u32>() as u32, 0)?;
                std::hint::spin_loop();
            }
        }
        Ok(())
    }

    fn write<T>(&self, buf: &ID3D11Buffer, data: &[T]) -> Result<(), WindowsError> {
        // SAFETY: The mapped buffer has at least the checked byte count and does not alias the source.
        unsafe {
            let mut desc = D3D11_BUFFER_DESC::default();
            buf.GetDesc(&mut desc);
            let bytes = std::mem::size_of_val(data);
            if bytes > desc.ByteWidth as usize {
                return Err(Error::from_hresult(E_INVALIDARG));
            }
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.dev.ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(data.as_ptr() as *const u8, m.pData as *mut u8, bytes);
            self.dev.ctx.Unmap(buf, 0);
        }
        Ok(())
    }

    pub fn waitable(&self) -> Option<HANDLE> {
        self.present.as_ref()?.chain.as_ref().map(|chain| *chain.waitable)
    }

    pub fn supports_transparency(&self) -> bool {
        self.present.as_ref().is_none_or(|p| matches!(p.target, WindowTarget::Composite(_)))
    }

    pub(crate) fn release_idle_buffers(&mut self) {
        let Some(present) = &mut self.present else { return };
        if !self.dev.warp || !matches!(present.target, WindowTarget::Composite(_)) || !present.shown || present.chain.is_none() {
            return;
        }
        // SAFETY: DirectComposition owns the visible frame. No wait or draw is active on this thread.
        unsafe {
            self.dev.ctx.OMSetRenderTargets(None, None);
            self.rtv = None;
            present.chain = None;
            syntra_gfx::diagnostics::event("surface.idle_release", 0);
            self.dev.ctx.Flush();
            if let Ok(device) = self.dev.device.cast::<IDXGIDevice3>() {
                device.Trim();
            }
        }
    }

    pub fn detach(&mut self) {
        self.present = None;
        self.rtv = None;
    }

    pub fn lost(&self, e: &WindowsError) -> bool {
        // SAFETY: The device remains owned while its removal status is read.
        device_lost(e.code()) || unsafe { self.dev.device.GetDeviceRemovedReason() }.is_err()
    }

    pub(crate) fn unchanged<B: TextBackend>(&self, size: (u32, u32), gfx: &Gfx<B>) -> bool {
        let Some((clear, instances)) = &self.previous else { return false };
        self.size == size
            && self.atlas_size == gfx.atlas_size()
            && !gfx.atlas_reset
            && gfx.uploads.data.is_empty()
            && !gfx.textures.has_changes()
            && *clear == gfx.dl.clear
            && *instances == gfx.dl.instances
            && self.present.as_ref().is_some_and(|p| p.shown)
            // SAFETY: The device is still owned and a lost device must follow the normal recovery path.
            && unsafe { self.dev.device.GetDeviceRemovedReason() }.is_ok()
    }

    pub(crate) fn renderer_name(&self) -> &'static str {
        if self.dev.warp {
            "d3d11-warp"
        } else {
            "d3d11-hardware"
        }
    }

    pub fn draw<B: TextBackend>(&mut self, gfx: &mut Gfx<B>) -> Result<(), WindowsError> {
        use syntra_gfx::diagnostics;
        let upload = diagnostics::span("gpu_upload");
        if self.atlas_size != gfx.atlas_size() {
            self.masks = None;
            self.colors = None;
            self.atlas_size = gfx.atlas_size();
        }
        for id in gfx.textures.evictions() {
            self.textures.remove(&id);
        }
        gfx.textures.upload::<WindowsError>(|u| {
            let (tex, view) = texture(&self.dev.device, (u.w, u.h), DXGI_FORMAT_R8G8B8A8_UNORM)?;
            update(&self.dev.ctx, &tex, (u.w, u.h), Slot { x: 0, y: 0, w: u.w, h: u.h }, &u.rgba, 4)?;
            self.textures.insert(u.id, view);
            Ok(())
        })?;
        AtlasPlane::upload(&mut self.masks, &self.dev, self.atlas_size, DXGI_FORMAT_A8_UNORM, &gfx.uploads.masks, &gfx.uploads.data)?;
        AtlasPlane::upload(&mut self.colors, &self.dev, self.atlas_size, DXGI_FORMAT_R8G8B8A8_UNORM, &gfx.uploads.rects, &gfx.uploads.data)?;
        gfx.uploads.clear();
        drop(upload);
        let list = &gfx.dl;
        // SAFETY: The immediate context and bound views belong to this device and instance ranges fit the uploaded buffer.
        unsafe {
            if self.rtv.is_none() {
                let present = com_output(self.present.as_mut())?;
                if present.chain.is_none() {
                    diagnostics::event("surface.recreate", 0);
                    present.chain = Some(SwapChain::new(&self.dev.device, self.size, &present.target)?);
                    present.shown = false;
                }
                let back: ID3D11Texture2D = com_output(present.chain.as_ref())?.swap.GetBuffer(0)?;
                let mut rtv = None;
                self.dev.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
                self.rtv = rtv;
            }
            let n = list.instances.len();
            self.reserve_instances(n)?;
            if n > 0 {
                self.write(&self.instances, &list.instances)?;
            }
            let (w, h) = self.size;
            let masks = self.masks.as_ref().or(self.colors.as_ref());
            let scale = |p: Option<&AtlasPlane>| p.map_or(1., |p| self.atlas_size as f32 / p.rows as f32);
            self.write(&self.globals, &[Globals { viewport: [w as f32, h as f32], mask_scale: scale(masks), color_scale: scale(self.colors.as_ref()) }])?;

            let d = &self.dev;
            let ctx = &d.ctx;
            let rtv = com_output(self.rtv.as_ref())?;
            ctx.OMSetRenderTargets(Some(std::slice::from_ref(&self.rtv)), None);
            let [r, g, b, a] = list.clear.to_f32();
            ctx.ClearRenderTargetView(rtv, &[r * a, g * a, b * a, a]);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            ctx.RSSetState(&d.raster);
            ctx.OMSetBlendState(&d.blend, None, u32::MAX);
            ctx.IASetInputLayout(&d.layout);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            let stride = size_of::<Instance>() as u32;
            ctx.IASetVertexBuffers(0, 1, Some(&Some(self.instances.clone())), Some(&stride), Some(&0));
            ctx.VSSetShader(&d.vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.globals.clone())]));
            ctx.PSSetShader(&d.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.globals.clone())]));
            ctx.PSSetShaderResources(0, Some(&[masks.map(|p| p.view.clone()), None, self.colors.as_ref().map(|p| p.view.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(d.sampler.clone())]));
            for batch in list.batches() {
                let view = batch.texture.map(|id| self.textures.get(&id).cloned().ok_or(E_INVALIDARG)).transpose()?;
                ctx.PSSetShaderResources(1, Some(&[view]));
                ctx.DrawInstanced(4, batch.range.len() as u32, 0, batch.range.start as u32);
            }
            ctx.PSSetShaderResources(0, Some(&[None, None, None]));
            if let Some(present) = &mut self.present {
                let chain = com_output(present.chain.as_mut())?;
                chain.swap.Present(1, DXGI_PRESENT(0)).ok()?;
                diagnostics::submit();
                if diagnostics::active() {
                    let mut stats = DXGI_FRAME_STATISTICS::default();
                    if chain.swap.GetFrameStatistics(&mut stats).is_ok() && stats.PresentCount != 0 {
                        diagnostics::display(stats.PresentCount, stats.PresentRefreshCount, stats.SyncRefreshCount, stats.SyncQPCTime);
                    }
                }
                if !present.shown {
                    if let WindowTarget::Composite(composition) = &present.target {
                        composition.show(&chain.swap)?;
                        diagnostics::event("surface.committed", 0);
                    }
                    present.shown = true;
                }
                if self.dev.warp && matches!(present.target, WindowTarget::Composite(_)) && list.instances.len() <= 1024 {
                    let (clear, instances) = self.previous.get_or_insert_with(Default::default);
                    *clear = list.clear;
                    instances.clone_from(&list.instances);
                } else {
                    self.previous = None;
                }
            }
            Ok(())
        }
    }

    fn read_texture<T>(&self, source: &ID3D11Texture2D, read: impl FnOnce(&D3D11_TEXTURE2D_DESC, &D3D11_MAPPED_SUBRESOURCE) -> T) -> Result<T, WindowsError> {
        // SAFETY: Both textures belong to this context and read finishes before Unmap.
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut staging = None;
            self.dev.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.ok_or_else(|| Error::from_hresult(E_POINTER))?;
            self.dev.ctx.CopyResource(&staging, source);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.dev.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let result = read(&desc, &map);
            self.dev.ctx.Unmap(&staging, 0);
            Ok(result)
        }
    }

    fn transfer(&self, next: &mut Self) -> Result<(), WindowsError> {
        if self.atlas_size != next.atlas_size {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: Each destination matches its source format and dimensions. UpdateSubresource copies before returning.
        unsafe {
            for (source, dest) in [(&self.masks, &mut next.masks), (&self.colors, &mut next.colors)] {
                if let Some(plane) = source {
                    *dest = Some(self.read_texture(&plane.texture, |desc, map| -> Result<_, WindowsError> {
                        let plane = AtlasPlane::new(&next.dev.device, desc.Width, desc.Height, desc.Format)?;
                        next.dev.ctx.UpdateSubresource(&plane.texture, 0, None, map.pData, map.RowPitch, 0);
                        Ok(plane)
                    })??);
                }
            }
            for (&id, view) in &self.textures {
                let source = view.GetResource()?.cast::<ID3D11Texture2D>()?;
                let view = self.read_texture(&source, |desc, map| -> Result<_, WindowsError> {
                    let (tex, view) = texture(&next.dev.device, (desc.Width, desc.Height), desc.Format)?;
                    next.dev.ctx.UpdateSubresource(&tex, 0, None, map.pData, map.RowPitch, 0);
                    Ok(view)
                })??;
                next.textures.insert(id, view);
            }
        }
        Ok(())
    }

    pub fn accelerate<B: TextBackend>(&mut self, device: D3dDevice, gfx: &mut Gfx<B>) -> Result<(), WindowsError> {
        let WindowTarget::Composite(composition) = &self.present.as_ref().ok_or(E_POINTER)?.target else { return Err(E_INVALIDARG.into()) };
        let mut next = Self::windowed(&device, self.size, self.atlas_size, WindowTarget::Composite(composition.clone()))?;
        self.transfer(&mut next)?;
        if let Err(error) = next.draw(gfx) {
            if let Some(previous) = &mut self.present {
                previous.shown = false;
            }
            return Err(error);
        }
        *self = next;
        Ok(())
    }

    pub fn capture(&self) -> Result<Rgba, WindowsError> {
        // SAFETY: The mapped render target has four bytes per pixel and each row is read before Unmap.
        unsafe {
            let back: ID3D11Texture2D = com_output(self.rtv.as_ref())?.GetResource()?.cast()?;
            self.read_texture(&back, |desc, map| {
                let (w, h) = (desc.Width as usize, desc.Height as usize);
                let mut raw = Vec::with_capacity(w * 4 * h);
                for y in 0..h {
                    let row = std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize), w * 4);
                    for &[b, g, r, a] in row.as_chunks::<4>().0 {
                        if a == 255 || a == 0 {
                            raw.extend([r, g, b, a]);
                        } else {
                            let alpha = u32::from(a);
                            let straight = |v: u8| ((u32::from(v) * 255 + alpha / 2) / alpha).min(255) as u8;
                            raw.extend([straight(r), straight(g), straight(b), a]);
                        }
                    }
                }
                Rgba { width: desc.Width, height: desc.Height, rgba: raw }
            })
        }
    }
}

fn offscreen_target(device: &ID3D11Device, (width, height): (u32, u32)) -> Result<ID3D11RenderTargetView, WindowsError> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let (mut texture, mut view) = (None, None);
    // SAFETY: Both descriptors and COM output slots remain live for the calls.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.ok_or_else(|| Error::from_hresult(E_POINTER))?;
        device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
    }
    view.ok_or_else(|| Error::from_hresult(E_POINTER))
}

impl D3dRenderer {
    pub fn new(dev: &D3dDevice, hwnd: HWND, size: (u32, u32), atlas_size: u32) -> Result<Self, WindowsError> {
        Composition::new(hwnd).and_then(|composition| Self::windowed(dev, size, atlas_size, WindowTarget::Composite(composition))).or_else(|error| {
            if device_lost(error.code()) {
                return Err(error);
            }
            eprintln!("Syntra: DirectComposition unavailable, using opaque presentation: {error}");
            Self::windowed(dev, size, atlas_size, WindowTarget::Opaque(hwnd))
        })
    }

    fn windowed(dev: &D3dDevice, (w, h): (u32, u32), atlas_size: u32, target: WindowTarget) -> Result<Self, WindowsError> {
        let chain = SwapChain::new(&dev.gpu.device, (w, h), &target)?;
        let present = Presentation { chain: Some(chain), shown: false, target };
        Self::with_target(dev, (w.max(1), h.max(1)), atlas_size, Some(present), None)
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), WindowsError> {
        if self.size != (width, height) {
            let present = self.present.as_ref().ok_or(E_POINTER)?;
            self.previous = None;
            self.rtv = None;
            if let Some(chain) = &present.chain {
                // SAFETY: All back buffer references have been released before resizing.
                unsafe {
                    self.dev.ctx.OMSetRenderTargets(None, None);
                    self.dev.ctx.Flush();
                    chain.swap.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, SWAP_FLAGS)?;
                }
            }
            self.size = (width, height);
        }
        Ok(())
    }
}

impl SwapChain {
    fn new(device: &ID3D11Device, (w, h): (u32, u32), target: &WindowTarget) -> Result<Self, WindowsError> {
        // SAFETY: The HWND outlives the swap chain and the wait handle is transferred to Owned.
        unsafe {
            let dxgi: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: match target {
                    WindowTarget::Composite(_) => DXGI_ALPHA_MODE_PREMULTIPLIED,
                    WindowTarget::Opaque(_) => DXGI_ALPHA_MODE_IGNORE,
                },
                Flags: SWAP_FLAGS.0 as u32,
                ..Default::default()
            };
            let swap: IDXGISwapChain2 = match target {
                WindowTarget::Composite(_) => factory.CreateSwapChainForComposition(device, &desc, None)?,
                WindowTarget::Opaque(hwnd) => {
                    let swap = factory.CreateSwapChainForHwnd(device, *hwnd, &desc, None, None)?;
                    factory.MakeWindowAssociation(*hwnd, DXGI_MWA_NO_ALT_ENTER)?;
                    swap
                }
            }
            .cast()?;
            swap.SetMaximumFrameLatency(1)?;
            let waitable = Owned::new(swap.GetFrameLatencyWaitableObject());
            if waitable.is_invalid() {
                return Err(E_POINTER.into());
            }

            Ok(Self { waitable, swap })
        }
    }
}
