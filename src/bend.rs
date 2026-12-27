//! Bends the picture of a window on the graphics card: one smooth surface, drawn anew for every picture of the screen.

use windows::core::{s, Interface, Result, PCSTR};
use windows::Win32::Foundation::{E_FAIL, HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

/// What the card needs to know about one window: `from` left, top, right, bottom; `to` the middle of the icon, its width, and
/// how opaque; `at` upper and lower end, how far the sides are bent, and the radius of the corners; `size` of the screen and
/// of the window. The formula is that of `flow::sides`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Shape { pub from: [f32; 4], pub to: [f32; 4], pub at: [f32; 4], pub size: [f32; 4] }

const ROWS: u32 = 240;
const CODE: &str = r#"
cbuffer C : register(b0) { float4 from; float4 to; float4 at; float4 size; };
Texture2D pic : register(t0); SamplerState how : register(s0);
struct V { float4 p : SV_Position; float2 u : TEXCOORD0; };
float smooth_(float t) { t = saturate(t); return t * t * (3 - 2 * t); }
V vs(uint id : SV_VertexID) {
    float v = (id / 2) / 240.0, s = id & 1;
    // A little larger than the picture on all sides, so there is room for the edge to fade out softly.
    float more = 1.5 / max(at.y - at.x, 1);
    v = lerp(-more, 1 + more, v);
    float y = lerp(at.x, at.y, v);
    float k = smooth_((y - from.y) / max(to.y - from.y, 1)) * at.z;
    float l = lerp(from.x, to.x - to.z / 2, k), r = lerp(from.z, to.x + to.z / 2, k);
    s += (s * 2 - 1) * 1.5 / max(r - l, 1);
    float x = lerp(l, r, s);
    V o; o.p = float4(x / size.x * 2 - 1, 1 - y / size.y * 2, 0, 1); o.u = float2(s, v); return o;
}
float4 ps(V i) : SV_Target {
    float2 q = abs(i.u - 0.5) * size.zw - size.zw * 0.5 + at.w;
    float d = length(max(q, 0)) + min(max(q.x, q.y), 0) - at.w;
    float a = saturate(0.5 - d / max(fwidth(d), 0.001)) * to.w;
    return float4(pic.Sample(how, i.u).rgb * a, a);
}"#;

fn compile(name: PCSTR, kind: PCSTR) -> Result<ID3DBlob> {
    let mut b = None;
    unsafe { D3DCompile(CODE.as_ptr() as _, CODE.len(), None, None, None, name, kind, 0, 0, &mut b, None)? };
    b.ok_or_else(|| E_FAIL.into())
}
fn bytes(b: &ID3DBlob) -> &[u8] { unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as _, b.GetBufferSize()) } }

pub struct Bend { dev: ID3D11Device, ctx: ID3D11DeviceContext, swap: IDXGISwapChain1, shape: ID3D11Buffer, _show: (IDCompositionDevice, IDCompositionTarget, IDCompositionVisual) }
impl Bend {
    pub fn new(win: HWND, w: u32, h: u32) -> Result<Bend> {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
            let (Some(dev), Some(ctx)) = (dev, ctx) else { return Err(E_FAIL.into()) };
            let dxgi: IDXGIDevice1 = dev.cast()?;
            // What is drawn shall be seen at once, and not wait in a line.
            dxgi.SetMaximumFrameLatency(1)?;
            let fac: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let swap = fac.CreateSwapChainForComposition(&dev, &DXGI_SWAP_CHAIN_DESC1 { Width: w, Height: h, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default() }, None)?;
            let show: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let t = show.CreateTargetForHwnd(win, true)?;
            let v = show.CreateVisual()?;
            v.SetContent(&swap)?;
            t.SetRoot(&v)?;
            show.Commit()?;
            let (a, b) = (compile(s!("vs"), s!("vs_4_0"))?, compile(s!("ps"), s!("ps_4_0"))?);
            let (mut vs, mut ps, mut shape, mut how, mut mix) = (None, None, None, None, None);
            dev.CreateVertexShader(bytes(&a), None, Some(&mut vs))?;
            dev.CreatePixelShader(bytes(&b), None, Some(&mut ps))?;
            dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size_of::<Shape>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut shape))?;
            dev.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_ANISOTROPIC, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxAnisotropy: 8, MaxLOD: f32::MAX, ..Default::default() }, Some(&mut how))?;
            let mut m = D3D11_BLEND_DESC::default();
            m.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: true.into(), SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_INV_SRC_ALPHA, BlendOp: D3D11_BLEND_OP_ADD, SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8 };
            dev.CreateBlendState(&m, Some(&mut mix))?;
            let mut round = None;
            dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() }, Some(&mut round))?;
            // One thing is all that is ever drawn, so everything is set once and stays.
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(vs.as_ref(), None);
            ctx.PSSetShader(ps.as_ref(), None);
            ctx.VSSetConstantBuffers(0, Some(&[shape.clone()]));
            ctx.PSSetConstantBuffers(0, Some(&[shape.clone()]));
            ctx.PSSetSamplers(0, Some(&[how]));
            ctx.OMSetBlendState(mix.as_ref(), None, u32::MAX);
            ctx.RSSetState(round.as_ref());
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0., TopLeftY: 0., Width: w as f32, Height: h as f32, MinDepth: 0., MaxDepth: 1. }]));
            Ok(Bend { dev, ctx, swap, shape: shape.ok_or(E_FAIL)?, _show: (show, t, v) })
        }
    }
    /// BGRA pixels, with smaller copies of them for when the picture gets small.
    pub fn picture(&self, px: &[u8], w: u32, h: u32) -> Result<ID3D11ShaderResourceView> {
        if px.len() < (w * h * 4) as usize { return Err(E_FAIL.into()) }
        unsafe {
            let mut t = None;
            self.dev.CreateTexture2D(&D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 0, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32, ..Default::default() }, None, Some(&mut t))?;
            let t = t.ok_or(E_FAIL)?;
            self.ctx.UpdateSubresource(&t, 0, None, px.as_ptr() as _, w * 4, 0);
            let mut v = None;
            self.dev.CreateShaderResourceView(&t, None, Some(&mut v))?;
            let v = v.ok_or(E_FAIL)?;
            self.ctx.GenerateMips(&v);
            Ok(v)
        }
    }
    /// Draws these and nothing else, and waits until the screen is ready for the next.
    pub fn frame<'a>(&self, all: impl Iterator<Item = (&'a ID3D11ShaderResourceView, Shape)>) -> Result<()> {
        unsafe {
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut target = None;
            self.dev.CreateRenderTargetView(&back, None, Some(&mut target))?;
            let target = target.ok_or(E_FAIL)?;
            self.ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            self.ctx.ClearRenderTargetView(&target, &[0.; 4]);
            for (p, s) in all {
                self.ctx.UpdateSubresource(&self.shape, 0, None, &s as *const _ as _, 0, 0);
                self.ctx.PSSetShaderResources(0, Some(&[Some(p.clone())]));
                self.ctx.Draw((ROWS + 1) * 2, 0);
            }
            self.swap.Present(1, DXGI_PRESENT(0)).ok()
        }
    }
}
