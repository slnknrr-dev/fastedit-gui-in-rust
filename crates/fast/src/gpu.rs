// SPDX-License-Identifier: AGPL-3.0-or-later
//! Where windows are drawn (--enable-gpu, --disable-gpu, --enable-gpu-igpu).
//!
//! - default: a Direct2D window target on the GPU the system picks;
//! - `--disable-gpu`: Direct2D draws with the CPU;
//! - `--enable-gpu-igpu` / `--disable-gpu-igpu`: a Direct3D 11 device on the
//!   integrated (low power) or discrete (high performance) GPU, a swap
//!   chain per window and a Direct2D device context drawing into it;
//! - `--enable-gpu`: the same Direct3D 11 path on the GPU the system prefers.

use std::cell::{Cell, OnceCell, RefCell};
use std::ops::Deref;

use fast_core::Gpu;
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use crate::editor::d2d;

thread_local! {
    static SETTINGS: Cell<Gpu> = Cell::new(Gpu::default());
    /// The Direct2D device on the chosen GPU, made once.
    static DEVICE: RefCell<Option<(ID3D11Device, ID2D1Device, IDXGIFactory2)>> = const { RefCell::new(None) };
    static FAILED: OnceCell<()> = const { OnceCell::new() };
}

pub(crate) fn set(g: Gpu) {
    SETTINGS.set(g);
}

pub(crate) fn get() -> Gpu {
    SETTINGS.get()
}

/// A Direct3D device and Direct2D device: on the integrated GPU, the
/// discrete one, or (`None`) the one the system prefers.
fn device(igpu: Option<bool>) -> Option<(ID3D11Device, ID2D1Device, IDXGIFactory2)> {
    if FAILED.with(|f| f.get().is_some()) {
        return None;
    }
    if let Some(d) = DEVICE.with(|d| d.borrow().clone()) {
        return Some(d);
    }
    let made = unsafe {
        (|| -> windows::core::Result<(ID3D11Device, ID2D1Device, IDXGIFactory2)> {
            let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let pref = match igpu {
                Some(true) => DXGI_GPU_PREFERENCE_MINIMUM_POWER,
                Some(false) => DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                None => DXGI_GPU_PREFERENCE_UNSPECIFIED,
            };
            let adapter: IDXGIAdapter1 = factory.EnumAdapterByGpuPreference(0, pref)?;
            let mut dev = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )?;
            let dev =
                dev.ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(-1)))?;
            let dxgi: IDXGIDevice = dev.cast()?;
            let f1: ID2D1Factory1 = d2d().cast()?;
            let d2 = f1.CreateDevice(&dxgi)?;
            Ok((dev, d2, factory.cast()?))
        })()
    };
    match made {
        Ok(d) => {
            DEVICE.with(|x| *x.borrow_mut() = Some(d.clone()));
            Some(d)
        }
        Err(_) => {
            // No such GPU or no Direct3D 11: the window target instead.
            let _ = FAILED.with(|f| f.set(()));
            None
        }
    }
}

/// The name of the GPU windows are drawn on, for Help > About.
pub(crate) fn describe() -> String {
    let g = get();
    if !g.images {
        return "CPU (--disable-gpu)".into();
    }
    if !g.text && g.igpu.is_none() {
        return "GPU chosen by Direct2D".into();
    }
    let name = device(g.igpu)
        .and_then(|(d, _, _)| unsafe {
            let a = d.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?;
            let desc = a.GetDesc().ok()?;
            let n = desc.Description.iter().position(|&c| c == 0).unwrap_or(128);
            Some(String::from_utf16_lossy(&desc.Description[..n]))
        })
        .unwrap_or_else(|| "not available, the system's choice is used".into());
    let which = match g.igpu {
        Some(true) => "integrated GPU",
        Some(false) => "discrete GPU",
        None => "default GPU",
    };
    format!("Direct3D 11 on the {which}: {name}")
}

enum Kind {
    Hwnd(ID2D1HwndRenderTarget),
    Swap {
        dc: ID2D1DeviceContext,
        chain: IDXGISwapChain1,
        dpi: f32,
    },
}

/// A window's drawing target. Derefs to the render target to draw with;
/// [`Target::resize`] and [`Target::end`] replace `Resize` and `EndDraw`.
pub(crate) struct Target {
    rt: ID2D1RenderTarget,
    kind: Kind,
}

impl Deref for Target {
    type Target = ID2D1RenderTarget;
    fn deref(&self) -> &ID2D1RenderTarget {
        &self.rt
    }
}

fn swap_target(
    dc: &ID2D1DeviceContext,
    chain: &IDXGISwapChain1,
    dpi: f32,
) -> windows::core::Result<()> {
    unsafe {
        let surface: IDXGISurface = chain.GetBuffer(0)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        let bmp = dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
        dc.SetTarget(&bmp);
        dc.SetDpi(dpi, dpi);
    }
    Ok(())
}

impl Target {
    /// A target for `hwnd` of `w`×`h` pixels at `dpi`.
    pub(crate) fn new(hwnd: HWND, w: u32, h: u32, dpi: f32) -> Option<Target> {
        let g = get();
        if g.images && (g.text || g.igpu.is_some()) {
            if let Some(t) = Target::swap(hwnd, w, h, dpi, g.igpu) {
                return Some(t);
            }
        }
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: if g.images {
                D2D1_RENDER_TARGET_TYPE_DEFAULT
            } else {
                D2D1_RENDER_TARGET_TYPE_SOFTWARE
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: w.max(1),
                height: h.max(1),
            },
            // No wait for the screen refresh: a frame is shown when drawn.
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        let rt = unsafe { d2d().CreateHwndRenderTarget(&props, &hp) }.ok()?;
        Some(Target {
            rt: rt.cast().ok()?,
            kind: Kind::Hwnd(rt),
        })
    }

    fn swap(hwnd: HWND, w: u32, h: u32, dpi: f32, igpu: Option<bool>) -> Option<Target> {
        let (d3d, dev, factory) = device(igpu)?;
        unsafe {
            let dc = dev
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .ok()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let chain = factory
                .CreateSwapChainForHwnd(&d3d, hwnd, &desc, None, None)
                .ok()?;
            swap_target(&dc, &chain, dpi).ok()?;
            Some(Target {
                rt: dc.cast().ok()?,
                kind: Kind::Swap { dc, chain, dpi },
            })
        }
    }

    pub(crate) fn resize(&self, w: u32, h: u32) {
        unsafe {
            match &self.kind {
                Kind::Hwnd(rt) => {
                    let _ = rt.Resize(&D2D_SIZE_U {
                        width: w.max(1),
                        height: h.max(1),
                    });
                }
                Kind::Swap { dc, chain, dpi } => {
                    dc.SetTarget(None);
                    if chain
                        .ResizeBuffers(
                            0,
                            w.max(1),
                            h.max(1),
                            DXGI_FORMAT_UNKNOWN,
                            DXGI_SWAP_CHAIN_FLAG(0),
                        )
                        .is_ok()
                    {
                        let _ = swap_target(dc, chain, *dpi);
                    }
                }
            }
        }
    }

    /// EndDraw, and Present for a swap chain. `Err` with
    /// D2DERR_RECREATE_TARGET when the target must be made again.
    pub(crate) fn end(&self) -> windows::core::Result<()> {
        unsafe {
            self.rt.EndDraw(None, None)?;
            if let Kind::Swap { chain, .. } = &self.kind {
                let hr = chain.Present(0, DXGI_PRESENT(0));
                if hr.is_err() {
                    // The GPU went away (driver update, unplugged): start over.
                    DEVICE.with(|d| *d.borrow_mut() = None);
                    return Err(windows::core::Error::from_hresult(D2DERR_RECREATE_TARGET));
                }
            }
        }
        Ok(())
    }
}
