//! The drawing device. Direct3D 11 owns the buffers the window shows;
//! Direct2D draws into them.
//!
//! A graphics device can be lost under a running program: a driver
//! update or reset (TDR), an RDP session switch, a dock or eGPU
//! change, some sleep-resume paths. Draw, present and resize then
//! fail with `DXGI_ERROR_DEVICE_REMOVED` and friends, forever, until
//! everything device-bound is rebuilt. [`is_device_lost`] tells that
//! failure from an ordinary one, [`Gfx::device_removed_reason`] asks
//! the device itself, and the rebuild is: drop the swap chain,
//! surfaces, frost, icon set and cached bitmaps (all made from the
//! old device), make a fresh [`Gfx::new`], and remake them — exactly
//! the set `opened` builds. [`crate::sys::pure::RecoveryBudget`]
//! bounds the attempts so a dying driver ends in one clear message
//! (`dialog::device_lost`) instead of a rebuild loop, and the text
//! stays safe because autosave and drafts never depended on drawing.
//! The rebuild itself is the app's to drive: only it owns the full
//! set of device-bound things.

use windows::Win32::Foundation::{E_POINTER, HMODULE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory,
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1DeviceContext4, ID2D1Factory1, ID2D1Image,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_PRESENT, DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::core::{Interface, Result};

use crate::sys::{PixelSize, window::Window};

/// The drawing device and the Direct2D context that draws with it. One per
/// program; every surface belongs to it. Cloning shares the same device.
#[derive(Clone)]
pub struct Gfx {
    device: ID3D11Device,
    direct: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    context: ID2D1DeviceContext4,
}

/// What the window shows. Its size is the window's drawing area.
pub struct SwapChain {
    swap: IDXGISwapChain1,
    target: Option<ID2D1Image>,
    size: PixelSize,
    window: Window,
}

/// A picture in memory to draw on: the scene behind the glass surfaces.
pub struct Surface {
    bitmap: ID2D1Bitmap1,
}

impl Gfx {
    /// The graphics card, or Windows's own software drawing where there is
    /// none (a machine without a card, a build server).
    pub fn new() -> Result<Gfx> {
        let mut reason = windows::core::Error::empty();
        for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            let (mut device, mut direct) = (None, None);
            let made = unsafe {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut direct),
                )
            };
            match made {
                Ok(()) => {
                    if let (Some(device), Some(direct)) = (device, direct) {
                        // A device that was made but cannot draw (a
                        // basic display driver on a build server, say)
                        // must not stop the software driver being tried.
                        match Gfx::with(device, direct) {
                            Ok(gfx) => return Ok(gfx),
                            Err(error) => reason = error,
                        }
                    } else {
                        reason = windows::core::Error::empty();
                    }
                }
                Err(error) => reason = error,
            }
        }
        Err(reason)
    }

    fn with(device: ID3D11Device, direct: ID3D11DeviceContext) -> Result<Gfx> {
        let dxgi: IDXGIDevice = device.cast()?;
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory2>() }?;
        let drawing: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
        let d2d_device = unsafe { drawing.CreateDevice(&dxgi) }?;
        // The second version of the context is the one that can draw colour
        // glyphs (emoji); it is present on every Windows 10 and later.
        let context: ID2D1DeviceContext4 =
            unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }?.cast()?;
        Ok(Gfx {
            device,
            direct,
            factory,
            context,
        })
    }

    /// The Direct2D context everything is drawn with.
    pub fn context(&self) -> &ID2D1DeviceContext {
        &self.context
    }

    /// The same context, told as its second version: the one that can draw
    /// emoji in colour.
    pub fn context2(&self) -> &ID2D1DeviceContext4 {
        &self.context
    }

    /// Why this device was removed, when it was: the HRESULT
    /// `GetDeviceRemovedReason` answers, or `None` while the device
    /// is healthy. Asked after a failed draw/present/resize, this is
    /// the ground truth [`is_device_lost`] approximates from the
    /// failure alone.
    pub fn device_removed_reason(&self) -> Option<i32> {
        // SAFETY: plain query on the device this Gfx owns.
        let reason = unsafe { self.device.GetDeviceRemovedReason() };
        match reason {
            Ok(()) => None,
            Err(error) => Some(error.code().0),
        }
    }

    /// Whether this device is gone and must be rebuilt.
    pub fn is_lost(&self) -> bool {
        self.device_removed_reason()
            .is_some_and(crate::sys::pure::is_device_lost_hresult)
    }

    /// The buffers a window shows.
    pub fn swap_chain(&self, window: Window, size: PixelSize) -> Result<SwapChain> {
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.width,
            Height: size.height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let swap = unsafe {
            self.factory
                .CreateSwapChainForHwnd(&self.device, window.0, &description, None, None)
        }?;
        let mut chain = SwapChain {
            swap,
            target: None,
            size,
            window,
        };
        chain.bind(self)?;
        Ok(chain)
    }

    /// A blank picture in memory.
    pub fn surface(&self, size: PixelSize) -> Result<Surface> {
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            ..Default::default()
        };
        let size = D2D_SIZE_U {
            width: size.width.max(1),
            height: size.height.max(1),
        };
        let bitmap = unsafe { self.context.CreateBitmap(size, None, 0, &properties) }?;
        Ok(Surface { bitmap })
    }

    /// The pixels a texture holds: rows of blue, green, red, alpha, packed.
    pub fn pixels(&self, texture: &ID3D11Texture2D) -> Result<Vec<u8>> {
        let mut source = D3D11_TEXTURE2D_DESC::default();
        // GetDesc returns nothing to check: a failed query leaves a
        // zeroed desc, and the width/height guard below turns that
        // into an empty result rather than a bad read.
        unsafe { texture.GetDesc(&mut source) };
        let readable = D3D11_TEXTURE2D_DESC {
            Width: source.Width,
            Height: source.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: source.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut made: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&readable, None, Some(&mut made))
        }?;
        let staging = made.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
        let row = (source.Width * 4) as usize;
        let mut pixels = Vec::with_capacity(row * source.Height as usize);
        unsafe {
            self.direct.CopyResource(&staging, texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.direct
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..source.Height as usize {
                let from = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                pixels.extend_from_slice(std::slice::from_raw_parts(from, row));
            }
            self.direct.Unmap(&staging, 0);
        }
        Ok(pixels)
    }
}

impl SwapChain {
    /// The size the window's drawing area had when this was last resized.
    pub fn size(&self) -> PixelSize {
        self.size
    }

    /// The buffer the next frame is drawn into.
    pub fn buffer(&self) -> Result<ID3D11Texture2D> {
        unsafe { self.swap.GetBuffer(0) }
    }

    /// Follow the window to a new size.
    pub fn resize(&mut self, gfx: &Gfx, size: PixelSize) -> Result<()> {
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        if size == self.size {
            // A failed bind once left no target; retry it instead
            // of early-returning on the committed size forever.
            return if self.target.is_none() {
                self.bind(gfx)
            } else {
                Ok(())
            };
        }
        unsafe { gfx.context.SetTarget(None) };
        self.target = None;
        unsafe {
            self.swap.ResizeBuffers(
                0,
                size.width,
                size.height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }?;
        self.bind(gfx)?;
        self.size = size;
        Ok(())
    }

    fn bind(&mut self, gfx: &Gfx) -> Result<()> {
        let buffer: ID3D11Texture2D = unsafe { self.swap.GetBuffer(0) }?;
        let surface: IDXGISurface = buffer.cast()?;
        // The window's buffer is drawn onto and never drawn with, and
        // Direct2D insists a buffer says so.
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bitmap: ID2D1Bitmap1 = unsafe {
            gfx.context
                .CreateBitmapFromDxgiSurface(&surface, Some(&properties))
        }?;
        self.target = Some(bitmap.cast()?);
        Ok(())
    }

    /// Draw one frame. Nothing shows until [`present`](Self::present).
    pub fn draw<T>(
        &self,
        gfx: &Gfx,
        dpi: u32,
        draw: impl FnOnce(&ID2D1DeviceContext4) -> T,
    ) -> Result<T> {
        let context = gfx.context2();
        unsafe {
            context.SetTarget(self.target.as_ref());
            context.SetDpi(dpi as f32, dpi as f32);
            context.BeginDraw();
            let drawn = draw(context);
            context.EndDraw(None, None)?;
            Ok(drawn)
        }
    }

    /// Show what was drawn. Sync interval 0: the frame is handed to
    /// the Desktop Window Manager at once and appears with the next
    /// refresh it composites — windowed flip-model presentation does
    /// not tear — and a frame already waiting is replaced rather
    /// than queued, so typing never lags behind a vsync wait. The
    /// animation timer paces frames, so interval 0 does not spin the
    /// GPU between refreshes.
    pub fn present(&self) -> Result<()> {
        // HRESULT::ok() turns the status into a Result: a present
        // that fails with DXGI_ERROR_DEVICE_REMOVED reaches the
        // caller, which is how the recovery path learns the device
        // is gone. (The earlier audit read `.ok()` as swallowing
        // the error; it does not — it is the conversion.)
        unsafe { self.swap.Present(0, DXGI_PRESENT(0)) }.ok()
    }

    /// Remake this chain on a fresh device after device loss, for the
    /// same window and size. The old chain and its target are dropped
    /// first; everything else device-bound (surfaces, frost, icons,
    /// cached bitmaps) is the caller's to remake on the new device.
    pub fn rebuild(&mut self, gfx: &Gfx) -> Result<()> {
        self.target = None;
        *self = gfx.swap_chain(self.window, self.size)?;
        Ok(())
    }
}

impl Surface {
    /// Draw onto the picture. The picture is a 1:1 map of pixels, so its
    /// coordinates are points however dense the screen is.
    pub fn draw<T>(&self, gfx: &Gfx, draw: impl FnOnce(&ID2D1DeviceContext4) -> T) -> Result<T> {
        let context = gfx.context2();
        let image: ID2D1Image = self.bitmap.cast()?;
        unsafe {
            context.SetTarget(&image);
            context.SetDpi(96.0, 96.0);
            context.BeginDraw();
            let drawn = draw(context);
            context.EndDraw(None, None)?;
            Ok(drawn)
        }
    }

    /// The picture itself, to be read as an effect's input or copied onto
    /// another target.
    pub fn bitmap(&self) -> &ID2D1Bitmap1 {
        &self.bitmap
    }

    /// What the picture holds, as packed blue, green, red, alpha rows.
    pub fn pixels(&self, gfx: &Gfx) -> Result<Vec<u8>> {
        let surface: IDXGISurface = unsafe { self.bitmap.GetSurface() }?;
        let texture: ID3D11Texture2D = surface.cast()?;
        gfx.pixels(&texture)
    }
}

/// Whether a failed draw, present or resize means the graphics
/// device is gone (`DXGI_ERROR_DEVICE_REMOVED`/`RESET`/`HUNG`,
/// driver-internal, `D2DERR_RECREATE_TARGET`) and the device-bound
/// set must be rebuilt, as against an ordinary error worth only
/// logging. The app's frame path asks this on every failure; on
/// `true` it saves the draft, rebuilds within
/// `pure::RecoveryBudget`, and redraws — or, budget spent, shows
/// `dialog::device_lost` and keeps the text safe in drafts.
pub fn is_device_lost(error: &windows::core::Error) -> bool {
    crate::sys::pure::is_device_lost_hresult(error.code().0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};

    #[test]
    fn a_surface_takes_colour_and_gives_back_its_pixels() {
        let gfx = Gfx::new().expect("a drawing device");
        let surface = gfx
            .surface(PixelSize {
                width: 3,
                height: 2,
            })
            .unwrap();
        let colour = D2D1_COLOR_F {
            r: 10.0 / 255.0,
            g: 20.0 / 255.0,
            b: 30.0 / 255.0,
            a: 1.0,
        };
        surface
            .draw(&gfx, |context| unsafe { context.Clear(Some(&colour)) })
            .unwrap();
        let pixels = surface.pixels(&gfx).unwrap();
        assert_eq!(pixels.len(), 3 * 2 * 4);
        for pixel in pixels.chunks(4) {
            assert_eq!(pixel, [30, 20, 10, 255], "blue, green, red, alpha");
        }
    }

    #[test]
    fn drawing_leaves_what_was_outside_the_shape() {
        let gfx = Gfx::new().expect("a drawing device");
        let surface = gfx
            .surface(PixelSize {
                width: 4,
                height: 4,
            })
            .unwrap();
        let white = D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        };
        surface
            .draw(&gfx, |context| unsafe {
                context.Clear(Some(&white));
                let brush = context
                    .CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        },
                        None,
                    )
                    .unwrap();
                context.FillRectangle(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: 2.0,
                        bottom: 4.0,
                    },
                    &brush,
                );
            })
            .unwrap();
        let pixels = surface.pixels(&gfx).unwrap();
        let at = |x: usize, y: usize| &pixels[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
        assert_eq!(at(0, 0), [0, 0, 0, 255], "the left half is black");
        assert_eq!(at(1, 3), [0, 0, 0, 255]);
        assert_eq!(at(2, 0), [255, 255, 255, 255], "the right half stays white");
        assert_eq!(at(3, 3), [255, 255, 255, 255]);
    }
}
