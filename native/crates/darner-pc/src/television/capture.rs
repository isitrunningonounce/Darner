//! A window's picture as Windows gives it, made as large as a television's film and into its kind of colours by the graphics card.
//!
//! The card's own unit for films does that (Direct3D 11's video processor), so nothing of ours runs on the processor for each pixel but the copy into
//! the film's planes, and for a console's screen ([`console`]) not even that. Windows says when a picture has come, and only the newest is taken: the one shown is never older than it has to be.
use std::mem::ManuallyDrop;

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory4};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, Result, factory};

use super::console;
use super::picture::{self, Picture};

const KIND: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

/// Windows' word that a picture has come.
struct Arrives(HANDLE);
// SAFETY: a handle may be used on any thread.
unsafe impl Send for Arrives {}
// SAFETY: as above.
unsafe impl Sync for Arrives {}
impl Drop for Arrives {
    fn drop(&mut self) {
        // SAFETY: ours, and whoever says something with it holds it.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(super) struct Capture {
    window: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    theirs: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// As large as the pool's pictures are.
    size: SizeInt32,
    arrives: std::sync::Arc<Arrives>,
    film: Option<Film>,
    screen: Option<Screen>,
    /// Pictures made for a console's screen, and those the card was not through with in time.
    shown: u64,
    late: u64,
}

/// What makes pictures of the one size into others of the other.
struct Turned {
    from: [u32; 2],
    to: [u32; 2],
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    kinds: ID3D11VideoProcessorEnumerator,
    unit: ID3D11VideoProcessor,
}

/// Films' pictures.
struct Film {
    turned: Turned,
    made: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
    /// The same where the processor can read it.
    read: ID3D11Texture2D,
}

/// The pictures of a console's screen, in textures of the renderer's device.
struct Screen {
    turned: Turned,
    views: [ID3D11VideoProcessorOutputView; console::COUNT],
    through: ID3D11Query,
}

impl Capture {
    pub(super) fn of(window: HWND) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        // SAFETY: Windows' interfaces, on a thread that has begun them.
        unsafe {
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            // (On the card the game is drawn on: another one could not write its textures.)
            let card = console::card().and_then(|card| CreateDXGIFactory1::<IDXGIFactory4>().and_then(|all| all.EnumAdapterByLuid::<IDXGIAdapter>(card)).ok());
            let kind = if card.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
            D3D11CreateDevice(card.as_ref(), kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
        }
        let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.expect("made"), context.expect("made"));
        let dxgi: IDXGIDevice = device.cast()?;
        // SAFETY: as above.
        let theirs: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        // SAFETY: as above; a window that has gone is an error.
        let item: GraphicsCaptureItem = unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(window)? };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&theirs, KIND, 2, size)?;
        // SAFETY: an event of ours, set back by whoever waits for it.
        let arrives = std::sync::Arc::new(Arrives(unsafe { CreateEventW(None, false, false, None)? }));
        let says = arrives.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            // SAFETY: held by this very closure.
            unsafe { SetEvent(says.0) }
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        // (Older versions of Windows know neither: there is a pointer in the picture then, and a line around the window.)
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture()?;
        Ok(Self { window, device, context, theirs, pool, session, size, arrives, film: None, screen: None, shown: 0, late: 0 })
    }

    pub(super) fn arrives(&self) -> HANDLE {
        self.arrives.0
    }

    /// Hands on the newest picture that has come, if one has and a television or a console is there for it.
    /// Whether one had come.
    pub(super) fn newest(&mut self) -> Result<bool> {
        let mut newest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            if let Some(older) = newest.replace(frame) {
                older.Close()?;
            }
        }
        let Some(frame) = newest else { return Ok(false) };
        let size = frame.ContentSize()?;
        let answer = if size == self.size {
            // SAFETY: Windows' picture, which is ours until it is closed.
            unsafe { frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface::<ID3D11Texture2D>() }.and_then(|from| self.turn(&from))
        } else {
            // (The window has another size now, and the next picture comes in it.)
            self.size = size;
            self.pool.Recreate(&self.theirs, KIND, 2, size)
        };
        frame.Close()?;
        answer.map(|()| true)
    }

    fn turn(&mut self, picture: &ID3D11Texture2D) -> Result<()> {
        let from = [self.size.Width as u32, self.size.Height as u32];
        let inside = inside(self.window, from);
        if let Some(to) = picture::size() {
            if self.film.as_ref().is_none_or(|f| (f.turned.from, f.turned.to) != (from, to)) {
                self.film = Some(Film::new(&self.device, &self.context, from, to)?);
            }
            let film = self.film.as_ref().expect("made above");
            film.turn(&self.context, picture, inside)?;
            picture::shows(film.taken(&self.context)?);
        }
        if console::is_on()
            && let Some(shared) = console::shared()
        {
            if self.screen.as_ref().is_none_or(|s| s.turned.from != from) {
                self.screen = Some(Screen::new(&self.device, &self.context, from, shared)?);
            }
            // (With none free the card is far behind, and the picture that is shown stays a moment longer.)
            if let Some(which) = console::free() {
                if self.screen.as_ref().expect("made above").turn(&self.context, picture, inside, which)? {
                    console::shows(which);
                    self.shown += 1;
                } else {
                    self.late += 1;
                }
                if (self.shown + self.late).is_power_of_two() {
                    tracing::info!("television: {} pictures for the console's screen, {} too late", self.shown, self.late);
                }
            }
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// The part of a window's picture that is inside its frame.
fn inside(window: HWND, picture: [u32; 2]) -> RECT {
    let (mut all, mut client, mut at) = (RECT::default(), RECT::default(), POINT::default());
    // SAFETY: plain questions with room for the answers.
    let known = unsafe {
        DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut all).cast(), size_of::<RECT>() as u32).is_ok()
            && GetClientRect(window, &mut client).is_ok()
            && ClientToScreen(window, &mut at).as_bool()
    };
    let whole = RECT { left: 0, top: 0, right: picture[0] as i32, bottom: picture[1] as i32 };
    if known { part([at.x - all.left, at.y - all.top], [client.right, client.bottom], whole) } else { whole }
}

fn part(at: [i32; 2], size: [i32; 2], whole: RECT) -> RECT {
    let r = RECT { left: at[0].max(0), top: at[1].max(0), right: (at[0] + size[0]).min(whole.right), bottom: (at[1] + size[1]).min(whole.bottom) };
    if r.right - r.left < 64 || r.bottom - r.top < 64 { whole } else { r }
}

/// Where a picture of the size `from` is shown whole in the middle of `to`.
fn whole_in([w, h]: [i32; 2], to: [u32; 2]) -> RECT {
    let (tw, th) = (i64::from(to[0]), i64::from(to[1]));
    let (w, h) = (i64::from(w.max(1)), i64::from(h.max(1)));
    let (nw, nh) = if w * th > h * tw { (tw, (tw * h / w).max(1)) } else { ((th * w / h).max(1), th) };
    // (Colours are kept for two rows and columns at once.)
    let (left, top) = ((tw - nw) / 2 & !1, (th - nh) / 2 & !1);
    RECT { left: left as i32, top: top as i32, right: (left + nw) as i32, bottom: (top + nh) as i32 }
}

/// Where a picture of the size `from` lies in the square that is shown as wide as a television.
fn whole_in_the_square(from: [i32; 2]) -> RECT {
    let r = whole_in(from, console::SHOWN);
    let [x, y] = [0, 1].map(|i| move |at: i32| (at * console::SIZE as i32 + console::SHOWN[i] as i32 / 2) / console::SHOWN[i] as i32);
    RECT { left: x(r.left), top: y(r.top), right: x(r.right), bottom: y(r.bottom) }
}

impl Turned {
    fn new(device: &ID3D11Device, context: &ID3D11DeviceContext, from: [u32; 2], to: [u32; 2], colours: DXGI_COLOR_SPACE_TYPE) -> Result<Self> {
        let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: from[0],
            InputHeight: from[1],
            OutputFrameRate: rate,
            OutputWidth: to[0],
            OutputHeight: to[1],
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let (video, films): (ID3D11VideoDevice, ID3D11VideoContext1) = (device.cast()?, context.cast()?);
        // SAFETY: objects of the one device.
        unsafe {
            let kinds = video.CreateVideoProcessorEnumerator(&content)?;
            let unit = video.CreateVideoProcessor(&kinds, 0)?;
            films.VideoProcessorSetStreamColorSpace1(&unit, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            films.VideoProcessorSetOutputColorSpace1(&unit, colours);
            films.VideoProcessorSetStreamAutoProcessingMode(&unit, 0, false);
            Ok(Self { from, to, device: video, context: films, kinds, unit })
        }
    }

    /// What it writes `into` with.
    fn view(&self, into: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorOutputView> {
        let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
        let mut view = None;
        // SAFETY: a texture of the same device.
        unsafe { self.device.CreateVideoProcessorOutputView(into, &self.kinds, &desc, Some(&mut view))? };
        Ok(view.expect("made"))
    }

    fn turn(&self, picture: &ID3D11Texture2D, inside: RECT, place: RECT, into: &ID3D11VideoProcessorOutputView) -> Result<()> {
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
        let mut input = None;
        // SAFETY: objects of the one device; the rectangles are read at once.
        unsafe {
            self.device.CreateVideoProcessorInputView(picture, &self.kinds, &desc, Some(&mut input))?;
            self.context.VideoProcessorSetStreamSourceRect(&self.unit, 0, true, Some(&inside));
            self.context.VideoProcessorSetStreamDestRect(&self.unit, 0, true, Some(&place));
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(input), ..Default::default() };
            let done = self.context.VideoProcessorBlt(&self.unit, into, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            done
        }
    }
}

impl Screen {
    fn new(device: &ID3D11Device, context: &ID3D11DeviceContext, from: [u32; 2], shared: [HANDLE; console::COUNT]) -> Result<Self> {
        let turned = Turned::new(device, context, from, [console::SIZE; 2], DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709)?;
        let opens: ID3D11Device1 = device.cast()?;
        let mut views = Vec::new();
        for handle in shared {
            // SAFETY: a texture the renderer shares for as long as the process lives.
            views.push(turned.view(&unsafe { opens.OpenSharedResource1::<ID3D11Texture2D>(handle)? })?);
        }
        let mut through = None;
        // SAFETY: a plain question of the card's.
        unsafe { device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut through))? };
        Ok(Self { turned, views: views.try_into().ok().expect("as many"), through: through.expect("made") })
    }

    /// Makes the picture `which`, and waits until the card is through with it. `false`: it took too long.
    fn turn(&self, context: &ID3D11DeviceContext, picture: &ID3D11Texture2D, inside: RECT, which: usize) -> Result<bool> {
        let place = whole_in_the_square([inside.right - inside.left, inside.bottom - inside.top]);
        self.turned.turn(picture, inside, place, &self.views[which])?;
        // SAFETY: the query and the room for its answer.
        unsafe {
            context.End(&self.through);
            context.Flush();
            for _ in 0..100 {
                let mut done = 0i32;
                context.GetData(&self.through, Some((&raw mut done).cast()), 4, 0)?;
                if done != 0 {
                    return Ok(true);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        Ok(false)
    }
}

impl Film {
    fn new(device: &ID3D11Device, context: &ID3D11DeviceContext, from: [u32; 2], to: [u32; 2]) -> Result<Self> {
        let texture = |usage, bind: D3D11_BIND_FLAG, access: D3D11_CPU_ACCESS_FLAG| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: to[0],
                Height: to[1],
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: usage,
                BindFlags: bind.0 as u32,
                CPUAccessFlags: access.0 as u32,
                MiscFlags: 0,
            };
            let mut made = None;
            // SAFETY: a texture as described, with nothing in it.
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut made))? };
            Ok(made.expect("made"))
        };
        let made = texture(D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_FLAG(0))?;
        let read = texture(D3D11_USAGE_STAGING, D3D11_BIND_FLAG(0), D3D11_CPU_ACCESS_READ)?;
        let turned = Turned::new(device, context, from, to, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709)?;
        let view = turned.view(&made)?;
        Ok(Self { turned, made, view, read })
    }

    fn turn(&self, context: &ID3D11DeviceContext, picture: &ID3D11Texture2D, inside: RECT) -> Result<()> {
        let place = whole_in([inside.right - inside.left, inside.bottom - inside.top], self.turned.to);
        self.turned.turn(picture, inside, place, &self.view)?;
        // SAFETY: two textures of one size and kind.
        unsafe { context.CopyResource(&self.read, &self.made) };
        Ok(())
    }

    /// What was made last, on the processor's side. It waits until the card is through with it.
    fn taken(&self, context: &ID3D11DeviceContext) -> Result<Picture> {
        let [w, h] = self.turned.to.map(|n| n as usize);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: a texture made for reading; it is let go below.
        unsafe { context.Map(&self.read, 0, D3D11_MAP_READ, 0, Some(&mut mapped))? };
        let long = mapped.RowPitch as usize;
        let rows = |first: usize, count: usize, wide: usize| {
            let mut all = Vec::with_capacity(count * wide);
            for y in first..first + count {
                // SAFETY: this kind has its rows of colour right behind those of brightness, all equally long.
                all.extend_from_slice(unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * long), wide) });
            }
            all
        };
        let picture = Picture { size: self.turned.to, luma: rows(0, h, w), chroma: rows(h, h / 2, w) };
        // SAFETY: mapped above, and nothing points into it any more.
        unsafe { context.Unmap(&self.read, 0) };
        Ok(picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sides(r: RECT) -> [i32; 4] {
        [r.left, r.top, r.right, r.bottom]
    }

    #[test]
    fn only_what_is_inside_the_frame_is_shown() {
        let whole = RECT { left: 0, top: 0, right: 1282, bottom: 752 };
        assert_eq!(sides(part([1, 31], [1280, 720], whole)), [1, 31, 1281, 751]);
        assert_eq!(sides(part([0, 0], [1282, 752], whole)), [0, 0, 1282, 752]);
        assert_eq!(sides(part([-8, -8], [1400, 900], whole)), [0, 0, 1282, 752], "one that is moved just now");
        assert_eq!(sides(part([0, 0], [0, 0], whole)), [0, 0, 1282, 752]);
    }

    #[test]
    fn another_shape_is_shown_whole_in_the_middle() {
        assert_eq!(sides(whole_in([1280, 720], [1920, 1080])), [0, 0, 1920, 1080]);
        assert_eq!(sides(whole_in([1024, 768], [1920, 1080])), [240, 0, 1680, 1080]);
        assert_eq!(sides(whole_in([2560, 1080], [1920, 1080])), [0, 134, 1920, 944]);
    }

    #[test]
    fn a_picture_fills_the_square_that_is_shown_as_wide_as_a_television() {
        assert_eq!(sides(whole_in_the_square([1280, 720])), [0, 0, 2048, 2048]);
        // (An old television's shape stays that once the square is stretched.)
        assert_eq!(sides(whole_in_the_square([640, 480])), [256, 0, 1792, 2048]);
    }

    /// The renderer's device finds in its texture what this one wrote.
    #[test]
    #[ignore = "needs a graphics card with a unit for films"]
    fn the_card_makes_a_consoles_screen_for_the_other_device() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::*;
        let from = [1280u32, 720];
        let pixels: Vec<u32> = (0..from[0] * from[1]).map(|i| if i % from[0] < from[0] / 2 { 0xFFFF_FFFF } else { 0xFFFF_8040 }).collect();
        // SAFETY: devices of the test's own; everything lives until the card is through.
        unsafe {
            let (mut device, mut context, mut other, mut picture) = (None, None, None, None);
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut other).unwrap();
            let other: ID3D12Device = other.unwrap();
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)).unwrap();
            let (device, context) = (device.unwrap(), context.unwrap());
            let desc = D3D11_TEXTURE2D_DESC {
                Width: from[0], Height: from[1], MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32, CPUAccessFlags: 0, MiscFlags: 0,
            };
            let first = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: from[0] * 4, SysMemSlicePitch: 0 };
            device.CreateTexture2D(&desc, Some(&first), Some(&mut picture)).unwrap();

            console::tests::there(&other);
            let screen = Screen::new(&device, &context, from, console::shared().unwrap()).unwrap();
            let which = console::free().unwrap();
            assert!(screen.turn(&context, &picture.unwrap(), RECT { left: 0, top: 0, right: 1280, bottom: 720 }, which).unwrap());
            console::shows(which);
            let made = console::drawn(&other, 1).expect("one is there");

            let row = console::SIZE * 4;
            let bytes = u64::from(row * console::SIZE);
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: bytes, Height: 1, DepthOrArraySize: 1, MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default()
            };
            let mut back: Option<ID3D12Resource> = None;
            other.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back).unwrap();
            let back = back.unwrap();
            let queue: ID3D12CommandQueue = other.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let memory: ID3D12CommandAllocator = other.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = other.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &memory, None).unwrap();
            let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R8G8B8A8_UNORM, Width: console::SIZE, Height: console::SIZE, Depth: 1, RowPitch: row };
            let mut to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(back.clone())), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint } },
            };
            let mut of = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(made)), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            list.CopyTextureRegion(&to, 0, 0, 0, &of, None);
            list.Close().unwrap();
            queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            let fence: ID3D12Fence = other.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.Signal(&fence, 1).unwrap();
            let began = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                assert!(began.elapsed().as_secs() < 5);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            ManuallyDrop::drop(&mut to.pResource);
            ManuallyDrop::drop(&mut of.pResource);
            let mut at = std::ptr::null_mut();
            back.Map(0, None, Some(&mut at)).unwrap();
            let texel = |x: usize, y: usize| at.cast::<[u8; 4]>().add(y * console::SIZE as usize + x).read();
            let near = |got: [u8; 4], want: [u8; 3]| got.iter().zip(want).all(|(&g, w)| g.abs_diff(w) <= 2);
            assert!(near(texel(300, 1000), [255; 3]), "white: {:?}", texel(300, 1000));
            assert!(near(texel(1700, 1000), [255, 128, 64]), "red first: {:?}", texel(1700, 1000));
            assert!(near(texel(1700, 4), [255, 128, 64]) && near(texel(1700, 2043), [255, 128, 64]), "from the top to the bottom");
            console::forget();
            console::tests::gone();
        }
    }

    /// The card's own answer, for a picture of one half white and one half red.
    #[test]
    #[ignore = "needs a graphics card with a unit for films"]
    fn the_card_makes_a_films_picture() {
        let (mut device, mut context) = (None, None);
        let (from, to) = ([1280u32, 720], [1920u32, 1080]);
        let pixels: Vec<u32> = (0..from[0] * from[1]).map(|i| if i % from[0] < from[0] / 2 { 0xFFFF_FFFF } else { 0xFFFF_0000 }).collect();
        // SAFETY: a device of the test's own, and a texture with as many pixels as it says.
        let (device, context, picture) = unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)).unwrap();
            let device = device.unwrap();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: from[0], Height: from[1], MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32, CPUAccessFlags: 0, MiscFlags: 0,
            };
            let first = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: from[0] * 4, SysMemSlicePitch: 0 };
            let mut picture = None;
            device.CreateTexture2D(&desc, Some(&first), Some(&mut picture)).unwrap();
            (device, context.unwrap(), picture.unwrap())
        };
        let turned = Film::new(&device, &context, from, to).unwrap();
        turned.turn(&context, &picture, RECT { left: 0, top: 0, right: 1280, bottom: 720 }).unwrap();
        let made = turned.taken(&context).unwrap();
        let luma = |x: usize| i32::from(made.luma[540 * 1920 + x]);
        let chroma = |x: usize| [0, 1].map(|i| i32::from(made.chroma[270 * 1920 + (x & !1) + i]));
        assert!((luma(400) - 235).abs() <= 2 && chroma(400).iter().all(|c| (c - 128).abs() <= 2), "white: {} {:?}", luma(400), chroma(400));
        let red = chroma(1500);
        assert!((luma(1500) - 63).abs() <= 3 && (red[0] - 102).abs() <= 3 && (red[1] - 240).abs() <= 3, "red, by 709: {} {red:?}", luma(1500));
    }

    /// Windows' own answer: a window of the test's, all of one colour inside its frame, comes as a film's picture.
    #[test]
    #[ignore = "shows a small window for a moment"]
    fn windows_gives_a_windows_picture() {
        use windows::Win32::Foundation::COLORREF;
        use windows::Win32::Graphics::Gdi::{CreateSolidBrush, FillRect, GetDC, ReleaseDC};
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::w;
        // SAFETY: a window of this thread's own, which goes away at the end.
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let style = WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
            let window = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOPMOST, w!("STATIC"), w!("Darner"), style, 60, 60, 660, 400, None, None, None, None).unwrap();
            let brush = CreateSolidBrush(COLORREF(0x0000_FF00));
            picture::tells_size([1280, 720]);
            let mut capture = Capture::of(window).unwrap();
            let began = std::time::Instant::now();
            let mut took = None;
            let got = loop {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                let mut r = RECT::default();
                GetClientRect(window, &mut r).unwrap();
                let dc = GetDC(Some(window));
                FillRect(dc, &r, brush);
                ReleaseDC(Some(window), dc);
                let from = std::time::Instant::now();
                capture.newest().unwrap();
                if let Some(shown) = picture::newest() {
                    took = Some(from.elapsed());
                    let at = |x: usize, y: usize| i32::from(shown.luma[y * 1280 + x]);
                    // Green, by 709, in the middle and just inside where the frame ends.
                    if [(640, 360), (640, 12)].iter().all(|&(x, y)| (at(x, y) - 173).abs() <= 3) {
                        break true;
                    }
                }
                if began.elapsed().as_secs() > 5 {
                    break false;
                }
                std::thread::sleep(std::time::Duration::from_millis(16));
            };
            println!("the last picture took {took:?}");
            drop(capture);
            DestroyWindow(window).unwrap();
            picture::forget();
            assert!(got, "the window's green has come");
        }
    }
}
