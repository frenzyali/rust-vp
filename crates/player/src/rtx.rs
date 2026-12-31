//! NVIDIA's RTX Video Super Resolution (issue 119): when a video is shown larger than it is, the
//! graphics card enlarges it with a trained model instead of plain stretching.
//!
//! libmpv does the work with its `d3d11vpp` filter. Two things make that less simple than it sounds:
//!
//! - **The driver says yes to everything.** With RTX video enhancement switched off in the NVIDIA app
//!   (as it is on a new PC), or on a card without it, the request is accepted all the same and the
//!   picture is stretched plainly, a little worse than libmpv does it. So [`check`] enlarges a test
//!   picture both ways and compares the results. The filter is only used if they differ.
//! - **The filter enlarges by a fixed factor.** [`Upscaler`] works it out from the size of the video
//!   and the size it is shown at, and takes the filter away when nothing is enlarged.
//!
//! [`Upscaler`] only decides; `Player` passes the decisions on to libmpv.

use std::time::{Duration, Instant};

/// What libmpv knows our filter by, so that no other filter is touched.
pub(crate) const FILTER_LABEL: &str = "@rtx";

/// Enlarging by less than this is left to libmpv: the model would have nothing to add.
const SMALLEST_FACTOR: f64 = 1.05;

/// A filter that is there stays until it enlarges by less than this. Lower than [`SMALLEST_FACTOR`],
/// so that a window at the limit does not switch it on and off.
const SMALLEST_FACTOR_TO_STAY: f64 = 1.03;

/// A filter that is there also stays while the right factor differs by less than this part of it, or
/// by less than so many pixels. The filter itself changes the size that libmpv reports, by a pixel, or
/// three when zoomed in: following that would start it anew for ever (a 720 x 576 DVD in 1920 x 1080
/// did). libmpv stretches the picture by the rest.
const CLOSE_ENOUGH: f64 = 0.01;
const CLOSE_ENOUGH_PIXELS: f64 = 6.0;

/// The largest picture asked for, as long and short side. More is slow, and the driver stops there.
const LARGEST_OUTPUT: (f64, f64) = (3840.0, 2160.0);

/// The shown size must have been the same for this long before the filter is changed, because every
/// change starts it anew: dragging the window's edge must not do that on each frame.
const SETTLE: Duration = Duration::from_millis(300);

/// How long libmpv gets to deliver the first enlarged frame before the filter counts as failed.
const START_TIME: Duration = Duration::from_secs(5);

/// How [`crate::Player::set_rtx_upscaling`] is doing at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RtxStatus {
    /// Not switched on.
    Off,
    /// Switched on, but nothing is being enlarged: no video, or one that is at least as large as it
    /// is shown.
    NotNeeded,
    /// About to start: the graphics card is being checked, or the first frame is not there yet.
    Starting,
    /// The graphics card is enlarging the video with RTX. Checked, not just asked for.
    Active,
    /// The card that draws the video has no RTX video enhancement.
    NoRtxCard,
    /// The PC has an NVIDIA RTX card, but Windows lets another one draw this program.
    OtherCardInUse,
    /// There is an RTX card, but it does not enhance video: most likely "Super Resolution" is switched
    /// off in the NVIDIA app, as it is on a new PC.
    OffInDriver,
    /// This video cannot be enhanced (HDR, or an unusual colour format).
    NotForThisVideo,
    /// It could not be started.
    Failed,
}

/// What [`check`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))] // nothing to check there
pub(crate) enum Finding {
    /// RTX changes the picture.
    Works,
    NoRtxCard,
    OtherCardInUse,
    OffInDriver,
    Failed,
}

/// What matters here of libmpv's `video-params`: the video as decoded, before any filter.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct VideoParams {
    /// The stored size in pixels.
    pub(crate) width: i64,
    pub(crate) height: i64,
    /// The same with the shape of the pixels applied: the size it is meant to be seen at.
    pub(crate) display_width: i64,
    pub(crate) display_height: i64,
    /// Degrees clockwise by which it is turned when shown.
    pub(crate) rotate: i64,
    /// How the pixels are stored; for pictures on the graphics card, how they are stored there.
    pub(crate) format: String,
    /// The transfer curve, which tells HDR from normal video.
    pub(crate) gamma: String,
}

impl VideoParams {
    /// Normal video in one of the usual formats: 4:2:0 with 8 or 10 bits.
    fn can_be_enhanced(&self) -> bool {
        let usual = ["nv12", "yuv420p", "p010", "yuv420p10"].contains(&self.format.as_str());
        usual && !["pq", "hlg"].contains(&self.gamma.as_str())
    }
}

/// How often libmpv has to enlarge `video` to fill `shown` (width and height in pixels of the screen,
/// possibly more than the window if it is cropped or zoomed). `applied` is the factor of the filter in
/// place, if there is one. `None` if no filter is needed.
fn factor(video: &VideoParams, shown: (i64, i64), applied: Option<f64>) -> Option<f64> {
    let (width, height) = (video.width as f64, video.height as f64);
    let (mut across, mut down) = (shown.0 as f64, shown.1 as f64);
    if width < 1.0 || height < 1.0 || across < 1.0 || down < 1.0 {
        return None;
    }
    if video.rotate.rem_euclid(180) == 90 {
        std::mem::swap(&mut across, &mut down);
    }
    // The pixels need not be square, and the filter knows only one factor: take the larger one, and
    // let libmpv shrink the other side a little.
    let needed = (across / width).max(down / height);
    let most = (LARGEST_OUTPUT.0 / width.max(height)).min(LARGEST_OUTPUT.1 / width.min(height));
    let factor = needed.min(most);
    let Some(applied) = applied else {
        return (factor >= SMALLEST_FACTOR).then_some(factor);
    };
    let close = (applied * CLOSE_ENOUGH).max(CLOSE_ENOUGH_PIXELS / width.min(height));
    let factor = if (factor - applied).abs() < close { applied } else { factor };
    (factor >= SMALLEST_FACTOR_TO_STAY).then_some(factor)
}

/// The filter as libmpv's `vf add` takes it.
pub(crate) fn filter(factor: f64) -> String {
    format!("{FILTER_LABEL}:d3d11vpp=scale={factor:.6}:scaling-mode=nvidia")
}

/// Something for the player to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Step {
    /// Run [`check`] and hand the result to [`Upscaler::found`].
    Check,
    /// Put the filter with this factor in place, instead of the one that may be there.
    Apply(f64),
    /// Take the filter away.
    Remove,
}

/// Decides when the filter is used, and with which factor.
#[derive(Debug, Default)]
pub(crate) struct Upscaler {
    wanted: bool,
    /// A new file was asked for and is not there yet: what is known is about the old one.
    loading: bool,
    video: Option<VideoParams>,
    /// The size the whole video is shown at.
    shown: Option<(i64, i64)>,
    /// The width of the frames as they leave libmpv's filters.
    output_width: i64,
    finding: Option<Finding>,
    checking: bool,
    /// The finding is old: check again when it matters.
    outdated: bool,
    /// The factor that would be right now, and since when.
    target: Option<(Option<f64>, Instant)>,
    /// The factor of the filter in place, and since when.
    applied: Option<(f64, Instant)>,
    /// It did not work for this file: leave it alone until the next one.
    gave_up: bool,
}

impl Upscaler {
    pub(crate) fn set_wanted(&mut self, wanted: bool) {
        if wanted && !self.wanted {
            self.outdated = true;
            self.gave_up = false;
        }
        self.wanted = wanted;
    }

    pub(crate) fn set_video(&mut self, video: Option<VideoParams>) {
        self.video = video;
    }

    pub(crate) fn set_shown(&mut self, shown: Option<(i64, i64)>) {
        self.shown = shown;
    }

    pub(crate) fn set_output_width(&mut self, width: i64) {
        self.output_width = width;
    }

    /// Another file is about to be opened. The factor belongs to the old one: a film in 4K enlarged
    /// like a small clip would be a picture of enormous size. Returns whether a filter has to go.
    ///
    /// The sizes are kept, not cleared: libmpv does not repeat one that is the same in both files.
    pub(crate) fn new_file(&mut self) -> bool {
        self.loading = true;
        self.target = None;
        self.gave_up = false;
        self.outdated = true;
        self.applied.take().is_some()
    }

    /// The new file is there. By the next [`Upscaler::step`] libmpv has reported its sizes, or that
    /// they are not known yet.
    pub(crate) fn file_loaded(&mut self) {
        self.loading = false;
        // If libmpv refused a filter in the meantime, that was still about the old file.
        self.gave_up = false;
    }

    /// The video that is playing, if it is known.
    fn playing(&self) -> Option<&VideoParams> {
        self.video.as_ref().filter(|_| !self.loading)
    }

    /// The setting in the NVIDIA app may have been changed (the user was in another program).
    pub(crate) fn may_have_changed(&mut self) {
        self.outdated = true;
    }

    pub(crate) fn found(&mut self, finding: Finding) {
        self.checking = false;
        self.finding = Some(finding);
    }

    /// libmpv refused the filter. It keeps the one that was to be replaced, so `applied` stays set: the
    /// next [`Upscaler::step`] or [`Upscaler::new_file`] takes that away.
    pub(crate) fn refused(&mut self) {
        self.gave_up = true;
    }

    /// The factor that is right for what is known now; `None` = no filter.
    fn wish(&self) -> Option<f64> {
        let video = self.playing().filter(|video| self.wanted && video.can_be_enhanced())?;
        self.factor(video)
    }

    fn factor(&self, video: &VideoParams) -> Option<f64> {
        factor(video, self.shown?, self.applied.map(|(factor, _)| factor))
    }

    /// What to do next, if anything. Call it on every frame until it gives `None`.
    pub(crate) fn step(&mut self, now: Instant) -> Option<Step> {
        let wish = self.wish();
        if let Some((_, since)) = self.applied
            && !self.enlarging()
            && now.duration_since(since) >= START_TIME
        {
            // libmpv drops a filter that fails while it runs, and plays on without it.
            self.applied = None;
            self.gave_up = true;
            return Some(Step::Remove);
        }
        if wish.is_some() && !self.gave_up && !self.checking && (self.outdated || self.finding.is_none()) {
            self.outdated = false;
            self.checking = true;
            return Some(Step::Check);
        }
        let usable = self.finding == Some(Finding::Works) && !self.gave_up;
        let wish = wish.filter(|_| usable);
        if self.target.is_none_or(|(target, _)| target != wish) {
            self.target = Some((wish, now));
        }
        // Switching off, and a driver that stopped doing it, need no waiting.
        let settled = self.target.is_some_and(|(_, since)| now.duration_since(since) >= SETTLE);
        if !settled && self.wanted && usable {
            return None;
        }
        match (wish, self.applied) {
            (Some(factor), applied) if applied.is_none_or(|(old, _)| old != factor) => {
                self.applied = Some((factor, now));
                Some(Step::Apply(factor))
            }
            (None, Some(_)) => {
                self.applied = None;
                Some(Step::Remove)
            }
            _ => None,
        }
    }

    /// How long until [`Upscaler::step`] should be called again although nothing has happened.
    pub(crate) fn wait(&self, now: Instant) -> Option<Duration> {
        let settling = self.target.filter(|(target, _)| *target != self.applied.map(|(factor, _)| factor));
        let starting = self.applied.filter(|_| !self.enlarging());
        let left = |since: Instant, time: Duration| time.saturating_sub(now.duration_since(since));
        let settling = settling.filter(|_| self.wanted).map(|(_, since)| left(since, SETTLE));
        let starting = starting.map(|(_, since)| left(since, START_TIME));
        settling.into_iter().chain(starting).min().filter(|left| !left.is_zero())
    }

    /// Enlarged frames are really coming out of the filter.
    fn enlarging(&self) -> bool {
        self.applied.is_some() && self.playing().is_some_and(|video| self.output_width > video.width)
    }

    pub(crate) fn status(&self) -> RtxStatus {
        if !self.wanted {
            return RtxStatus::Off;
        }
        let Some(video) = self.playing() else { return RtxStatus::NotNeeded };
        if self.factor(video).is_none() {
            return RtxStatus::NotNeeded;
        }
        if !video.can_be_enhanced() {
            return RtxStatus::NotForThisVideo;
        }
        if self.gave_up {
            return RtxStatus::Failed;
        }
        match self.finding {
            None => RtxStatus::Starting,
            Some(Finding::Works) if self.enlarging() => RtxStatus::Active,
            Some(Finding::Works) => RtxStatus::Starting,
            Some(Finding::NoRtxCard) => RtxStatus::NoRtxCard,
            Some(Finding::OtherCardInUse) => RtxStatus::OtherCardInUse,
            Some(Finding::OffInDriver) => RtxStatus::OffInDriver,
            Some(Finding::Failed) => RtxStatus::Failed,
        }
    }
}

/// Whether RTX really improves pictures on this PC at the moment. Takes a fraction of a second, so
/// never call it on the UI thread; everything it uses is let go before it returns.
#[cfg(windows)]
pub(crate) fn check() -> Finding {
    gpu::check().unwrap_or(Finding::Failed)
}

#[cfg(windows)]
mod gpu {
    use windows::Win32::Foundation::{HMODULE, RECT};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_DESC, IDXGIAdapter, IDXGIDevice, IDXGIFactory};
    use windows::core::{Error, GUID, Interface, Result};

    use super::Finding;

    const NVIDIA: u32 = 0x10de;

    /// The driver's extension for video processing and the request "super resolution on", as libmpv
    /// and Chromium send them.
    const NVIDIA_VIDEO: GUID = GUID::from_u128(0xd43ce1b3_1f4b_48ac_baee_c3c25375e6f7);

    #[repr(C)]
    struct Request {
        version: u32,
        method: u32,
        enable: u32,
    }

    const SMALL: (u32, u32) = (640, 360);
    const LARGE: (u32, u32) = (1280, 720);
    /// How many frames RTX gets to show an effect: the driver may still be loading the model.
    const TRIES: usize = 30;

    fn is_rtx(adapter: &DXGI_ADAPTER_DESC) -> bool {
        let end = adapter.Description.iter().position(|&unit| unit == 0).unwrap_or(adapter.Description.len());
        adapter.VendorId == NVIDIA && String::from_utf16_lossy(&adapter.Description[..end]).contains("RTX")
    }

    /// A black and white test picture with slanted edges and thin lines, which is what the model
    /// works on. Brightness first, then (half as high) neutral colour: the NV12 format.
    pub(super) fn test_picture(width: usize, height: usize) -> Vec<u8> {
        let mut picture = Vec::with_capacity(width * height * 3 / 2);
        for y in 0..height {
            for x in 0..width {
                let slanted = (x * 3 + y * 5) / 37 + (x * 2 + height * 7 - y * 7) / 53;
                let bright = slanted.is_multiple_of(2) || (x + y / 3).is_multiple_of(41);
                picture.push(if bright { 210 } else { 40 });
            }
        }
        picture.resize(width * height * 3 / 2, 128);
        picture
    }

    pub(super) fn check() -> Result<Finding> {
        let (mut device, mut context) = (None, None);
        // SAFETY: valid out-pointers. No adapter given = the one Windows picks for this program, which
        // is how libmpv chooses as well.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut device),
                None,
                Some(&raw mut context),
            )
        }?;
        let (Some(device), Some(context)) = (device, context) else {
            return Err(Error::empty());
        };
        // SAFETY: plain queries on live objects.
        let adapter = unsafe { device.cast::<IDXGIDevice>()?.GetAdapter() }?;
        // SAFETY: as above.
        if !is_rtx(&unsafe { adapter.GetDesc() }?) {
            return Ok(if another_is_rtx(&adapter) { Finding::OtherCardInUse } else { Finding::NoRtxCard });
        }
        let changed = Enlarger::new(device, context)?.rtx_changes_the_picture()?;
        Ok(if changed { Finding::Works } else { Finding::OffInDriver })
    }

    /// Whether the PC has an RTX card besides the one in use (common in laptops).
    fn another_is_rtx(adapter: &IDXGIAdapter) -> bool {
        // SAFETY: plain queries on live objects.
        let Ok(factory) = (unsafe { adapter.GetParent::<IDXGIFactory>() }) else { return false };
        // SAFETY: as above; the list ends with an error.
        let mut all = (0..).map_while(|index| unsafe { factory.EnumAdapters(index) }.ok());
        // SAFETY: as above.
        all.any(|other| unsafe { other.GetDesc() }.is_ok_and(|description| is_rtx(&description)))
    }

    /// Enlarges the test picture on the graphics card, in the same way as libmpv's filter.
    struct Enlarger {
        context: ID3D11DeviceContext,
        video: ID3D11VideoContext,
        processor: ID3D11VideoProcessor,
        input: ID3D11VideoProcessorInputView,
        output: ID3D11VideoProcessorOutputView,
        enlarged: ID3D11Texture2D,
        /// The same picture where the processor can read it.
        readable: ID3D11Texture2D,
    }

    impl Enlarger {
        fn new(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Self> {
            let rate = DXGI_RATIONAL { Numerator: 30, Denominator: 1 };
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: SMALL.0,
                InputHeight: SMALL.1,
                OutputFrameRate: rate,
                OutputWidth: LARGE.0,
                OutputHeight: LARGE.1,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let picture = test_picture(SMALL.0 as usize, SMALL.1 as usize);
            let data = D3D11_SUBRESOURCE_DATA { pSysMem: picture.as_ptr().cast(), SysMemPitch: SMALL.0, SysMemSlicePitch: 0 };
            let target = D3D11_BIND_RENDER_TARGET.0 as u32;
            let small = texture(&device, SMALL, D3D11_USAGE_DEFAULT, target, 0, Some(&data))?;
            let enlarged = texture(&device, LARGE, D3D11_USAGE_DEFAULT, target, 0, None)?;
            let readable = texture(&device, LARGE, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, None)?;
            let videos: ID3D11VideoDevice = device.cast()?;
            let video: ID3D11VideoContext = context.cast()?;
            let input_view = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let output_view = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let (mut input, mut output) = (None, None);
            // SAFETY: live objects of one device, and descriptions and out-pointers that outlive the
            // calls.
            let processor = unsafe {
                let kinds = videos.CreateVideoProcessorEnumerator(&content)?;
                videos.CreateVideoProcessorInputView(&small, &kinds, &input_view, Some(&raw mut input))?;
                videos.CreateVideoProcessorOutputView(&enlarged, &kinds, &output_view, Some(&raw mut output))?;
                videos.CreateVideoProcessor(&kinds, 0)?
            };
            let (Some(input), Some(output)) = (input, output) else {
                return Err(Error::empty());
            };
            let whole = |(width, height): (u32, u32)| RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
            // SAFETY: live objects of one device; the rectangles outlive the calls.
            unsafe {
                video.VideoProcessorSetStreamFrameFormat(&processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
                // Else the driver's other improvements would count as well.
                video.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
                video.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&whole(SMALL)));
                video.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&whole(LARGE)));
                video.VideoProcessorSetOutputTargetRect(&processor, true, Some(&whole(LARGE)));
            }
            Ok(Self { context, video, processor, input, output, enlarged, readable })
        }

        fn rtx_changes_the_picture(&self) -> Result<bool> {
            let plain = self.enlarge(0)?;
            let request = Request { version: 1, method: 2, enable: 1 };
            // SAFETY: the driver reads a request of the given size, which outlives the call.
            let answer = unsafe {
                self.video.VideoProcessorSetStreamExtension(
                    &self.processor,
                    0,
                    &NVIDIA_VIDEO,
                    size_of::<Request>() as u32,
                    (&raw const request).cast(),
                )
            };
            if answer < 0 {
                return Ok(false);
            }
            for frame in 1..=TRIES {
                if self.enlarge(frame as u32)? != plain {
                    return Ok(true);
                }
            }
            Ok(false)
        }

        /// Enlarges the picture once more and gives its brightness values.
        fn enlarge(&self, frame: u32) -> Result<Vec<u8>> {
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: std::mem::ManuallyDrop::new(Some(self.input.clone())),
                ..Default::default()
            };
            // SAFETY: live objects of one device; `stream` outlives the call.
            let done = unsafe { self.video.VideoProcessorBlt(&self.processor, &self.output, frame, std::slice::from_ref(&stream)) };
            // SAFETY: the reference taken above is given back once and not used afterwards.
            unsafe { std::mem::ManuallyDrop::drop(&mut stream.pInputSurface) };
            done?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: both textures have the same size and format, and the second may be read by the
            // processor. Map waits until the graphics card is done with it.
            unsafe {
                self.context.CopyResource(&self.readable, &self.enlarged);
                self.context.Map(&self.readable, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))?;
            }
            let (width, height) = (LARGE.0 as usize, LARGE.1 as usize);
            let mut picture = Vec::with_capacity(width * height);
            for row in 0..height {
                // SAFETY: a mapped picture has `height` rows of at least `width` bytes, `RowPitch`
                // apart, and stays valid until Unmap.
                let row = unsafe {
                    std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(row * mapped.RowPitch as usize), width)
                };
                picture.extend_from_slice(row);
            }
            // SAFETY: mapped above; its memory is not used afterwards.
            unsafe { self.context.Unmap(&self.readable, 0) };
            Ok(picture)
        }
    }

    fn texture(
        device: &ID3D11Device,
        (width, height): (u32, u32),
        usage: D3D11_USAGE,
        bind: u32,
        access: u32,
        data: Option<&D3D11_SUBRESOURCE_DATA>,
    ) -> Result<ID3D11Texture2D> {
        let description = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: usage,
            BindFlags: bind,
            CPUAccessFlags: access,
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: the description and the picture data, which has the size that the description says,
        // outlive the call.
        unsafe { device.CreateTexture2D(&description, data.map(std::ptr::from_ref), Some(&raw mut texture)) }?;
        texture.ok_or_else(Error::empty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(width: i64, height: i64) -> VideoParams {
        VideoParams {
            width,
            height,
            display_width: width,
            display_height: height,
            rotate: 0,
            format: "nv12".to_owned(),
            gamma: "bt.1886".to_owned(),
        }
    }

    /// Switched on, with a small video in a window of 1920 x 1080 and a driver that does it.
    fn ready(now: Instant) -> Upscaler {
        let mut up = Upscaler::default();
        up.set_wanted(true);
        up.set_video(Some(video(1280, 720)));
        up.set_shown(Some((1920, 1080)));
        assert_eq!(up.step(now), Some(Step::Check));
        up.found(Finding::Works);
        up
    }

    fn running(now: Instant) -> Upscaler {
        let mut up = ready(now);
        assert_eq!(up.step(now), None, "waits until the size has settled");
        assert_eq!(up.step(now + SETTLE), Some(Step::Apply(1.5)));
        up.set_output_width(1920);
        assert_eq!(up.status(), RtxStatus::Active);
        up
    }

    #[test]
    fn the_factor_follows_the_shown_size() {
        assert_eq!(factor(&video(1280, 720), (1920, 1080), None), Some(1.5));
        assert_eq!(factor(&video(1920, 1080), (1920, 1080), None), None, "as large as it is shown");
        assert_eq!(factor(&video(3840, 2160), (1920, 1080), None), None, "made smaller");
        assert_eq!(factor(&video(1280, 720), (1300, 731), None), None, "hardly enlarged");
        assert_eq!(factor(&video(0, 0), (1920, 1080), None), None);
        assert_eq!(factor(&video(1280, 720), (0, 0), None), None);
    }

    #[test]
    fn the_factor_minds_turned_videos_and_pixels_that_are_not_square() {
        let turned = VideoParams { rotate: 90, ..video(640, 360) };
        assert_eq!(factor(&turned, (540, 960), None), Some(1.5));
        let turned = VideoParams { rotate: 270, ..video(640, 360) };
        assert_eq!(factor(&turned, (540, 960), None), Some(1.5));
        // A DVD: 720 x 576, meant to be seen at 1024 x 576.
        assert_eq!(factor(&video(720, 576), (1920, 1080), None), Some(1920.0 / 720.0));
    }

    #[test]
    fn the_enlarged_picture_never_gets_larger_than_4k() {
        assert_eq!(factor(&video(1920, 1080), (7680, 4320), None), Some(2.0));
        assert_eq!(factor(&video(1080, 1920), (4320, 7680), None), Some(2.0), "upright too");
        assert_eq!(factor(&video(3840, 2160), (7680, 4320), None), None);
    }

    #[test]
    fn the_filter_is_named_and_asks_for_nvidia() {
        assert_eq!(filter(1.5), "@rtx:d3d11vpp=scale=1.500000:scaling-mode=nvidia");
    }

    #[test]
    fn switched_off_it_does_nothing_at_all() {
        let now = Instant::now();
        let mut up = Upscaler::default();
        up.set_video(Some(video(640, 360)));
        up.set_shown(Some((1920, 1080)));
        assert_eq!(up.step(now), None, "not even the check");
        assert_eq!(up.wait(now), None);
        assert_eq!(up.status(), RtxStatus::Off);
    }

    #[test]
    fn a_large_video_does_not_even_start_the_check() {
        let now = Instant::now();
        let mut up = Upscaler::default();
        up.set_wanted(true);
        assert_eq!((up.step(now), up.status()), (None, RtxStatus::NotNeeded));
        up.set_video(Some(video(3840, 2160)));
        up.set_shown(Some((1920, 1080)));
        assert_eq!((up.step(now), up.status()), (None, RtxStatus::NotNeeded));
    }

    #[test]
    fn it_is_active_only_when_larger_frames_come_out() {
        let now = Instant::now();
        let mut up = ready(now);
        assert_eq!(up.status(), RtxStatus::Starting);
        up.step(now);
        assert_eq!(up.wait(now), Some(SETTLE));
        assert_eq!(up.step(now + SETTLE), Some(Step::Apply(1.5)));
        up.set_output_width(1280);
        assert_eq!(up.status(), RtxStatus::Starting, "accepted is not enough");
        up.set_output_width(1920);
        assert_eq!(up.status(), RtxStatus::Active);
        assert_eq!(up.step(now + START_TIME * 2), None, "nothing more to do");
        assert_eq!(up.wait(now + START_TIME * 2), None);
    }

    #[test]
    fn a_driver_that_does_not_do_it_leaves_the_picture_to_libmpv() {
        let now = Instant::now();
        for (finding, status) in [
            (Finding::OffInDriver, RtxStatus::OffInDriver),
            (Finding::NoRtxCard, RtxStatus::NoRtxCard),
            (Finding::OtherCardInUse, RtxStatus::OtherCardInUse),
            (Finding::Failed, RtxStatus::Failed),
        ] {
            let mut up = ready(now);
            up.found(finding);
            assert_eq!(up.step(now), None);
            assert_eq!(up.step(now + SETTLE), None, "{finding:?}");
            assert_eq!(up.status(), status);
        }
    }

    #[test]
    fn a_window_being_resized_changes_the_filter_once() {
        let start = Instant::now() + START_TIME;
        let mut up = running(start);
        let mut now = start + SETTLE;
        for width in (1300..1800).step_by(50) {
            now += Duration::from_millis(30);
            up.set_shown(Some((width, width * 9 / 16)));
            assert_eq!(up.step(now), None, "still moving");
        }
        up.set_shown(Some((2560, 1440)));
        assert_eq!(up.step(now), None);
        assert_eq!(up.step(now + SETTLE), Some(Step::Apply(2.0)));
        up.set_shown(Some((1280, 720)));
        assert_eq!(up.step(now + SETTLE), None);
        assert_eq!(up.step(now + SETTLE * 2), Some(Step::Remove), "at its own size");
        assert_eq!(up.status(), RtxStatus::NotNeeded);
    }

    /// The size libmpv reports for a video of this stored size and pixel shape in a window, with our
    /// filter in place or without. Follows its own rounding: compared with the real one it was the same
    /// or one pixel off.
    fn shown_by_libmpv(stored: (i64, i64), pixel: (i64, i64), window: (i64, i64), scale: Option<f64>) -> (i64, i64) {
        let (width, height) = scale.map_or(stored, |scale| {
            // The frames get even sides, the picture in them ends where it ends.
            ((stored.0 as f64 * scale) as i64, (stored.1 as f64 * scale) as i64)
        });
        let (width, height) = if pixel.0 >= pixel.1 {
            (width * pixel.0 / pixel.1, height)
        } else {
            (width, height * pixel.1 / pixel.0)
        };
        let high = (window.0 as f32 / width as f32 * height as f32) as i64;
        if high <= window.1 {
            return (window.0, high);
        }
        ((window.1 as f32 / height as f32 * width as f32) as i64, window.1)
    }

    /// Lets the filter change the size that libmpv reports, again and again, as it does in real life.
    /// Returns how often the filter was changed.
    fn changes_until_quiet(up: &mut Upscaler, now: &mut Instant, shown: impl Fn(Option<f64>) -> (i64, i64)) -> usize {
        let mut scale = None;
        up.set_shown(Some(shown(scale)));
        let mut changes = 0;
        // Time for up to eight changes.
        for _ in 0..24 {
            match up.step(*now) {
                Some(Step::Apply(factor)) => {
                    scale = Some(factor);
                    up.set_output_width(10_000);
                    changes += 1;
                }
                Some(Step::Remove) => {
                    scale = None;
                    changes += 1;
                }
                Some(Step::Check) => up.found(Finding::Works),
                None => {}
            }
            up.set_shown(Some(shown(scale)));
            *now += SETTLE / 2;
        }
        changes
    }

    #[test]
    fn a_dvd_does_not_make_the_filter_start_again_and_again() {
        // As the real libmpv reported it: 1920 wide without the filter, 1919 with 2.666667, and 1920
        // again with 2.665278, the factor that belongs to 1919.
        let mut now = Instant::now();
        let mut up = Upscaler::default();
        up.set_wanted(true);
        up.set_video(Some(video(720, 576)));
        let changes = changes_until_quiet(&mut up, &mut now, |scale| match scale {
            Some(scale) if scale > 2.666 => (1919, 1080),
            _ => (1920, 1080),
        });
        assert_eq!(changes, 1);
        assert_eq!(up.wait(now), None, "at rest");
    }

    #[test]
    fn every_video_in_every_window_comes_to_rest() {
        let videos = [
            ((720, 576), (64, 45)),
            ((720, 576), (16, 15)),
            ((720, 480), (32, 27)),
            ((720, 480), (8, 9)),
            ((352, 288), (12, 11)),
            ((176, 144), (12, 11)),
            ((320, 240), (1, 1)),
            ((480, 60), (1, 1)),
            ((638, 358), (1, 1)),
            ((854, 480), (1, 1)),
            ((1024, 576), (1, 1)),
            ((1280, 536), (1, 1)),
            ((1280, 720), (1, 1)),
            ((1440, 1080), (4, 3)),
            ((1080, 1920), (1, 1)),
            ((1920, 800), (1, 1)),
            ((1920, 1080), (1, 1)),
            ((3640, 2048), (1, 1)),
        ];
        let mut windows: Vec<(i64, i64)> = (320..3900).step_by(37).map(|width| (width, width * 9 / 16)).collect();
        windows.extend((300..2600).step_by(41).map(|width| (width, 701)));
        windows.extend((300..2200).step_by(43).map(|height| (1601, height)));
        windows.extend([(1920, 1080), (2560, 1440), (3840, 2160), (7680, 4320), (3440, 1440), (480, 270)]);
        let mut now = Instant::now();
        for (stored, pixel) in videos {
            for &window in &windows {
                // The last pixel is never certain, so try the neighbours too, also zoomed in.
                for (off, zoom) in [((0, 0), 1), ((-1, 0), 1), ((0, 1), 1), ((1, -1), 1), ((-1, -1), 3), ((1, 0), 3)] {
                    let mut up = Upscaler::default();
                    up.set_wanted(true);
                    up.set_video(Some(video(stored.0, stored.1)));
                    let changes = changes_until_quiet(&mut up, &mut now, |scale| {
                        let (width, height) = shown_by_libmpv(stored, pixel, window, scale);
                        let (across, down) = if scale.is_some() { off } else { (0, 0) };
                        ((width + across) * zoom, (height + down) * zoom)
                    });
                    assert!(changes <= 1, "{stored:?} {pixel:?} in {window:?}, {off:?}, zoom {zoom}: {changes} changes");
                }
            }
        }
    }

    #[test]
    fn a_window_resized_a_little_keeps_the_filter_until_it_adds_up() {
        let start = Instant::now();
        let mut up = running(start);
        let mut now = start + SETTLE;
        let mut steps = Vec::new();
        for width in (1920..=1980).step_by(6) {
            up.set_shown(Some((width, width * 9 / 16)));
            steps.extend(up.step(now));
            now += SETTLE;
            steps.extend(up.step(now));
        }
        assert_eq!(steps, [Step::Apply(1944.0 / 1280.0), Step::Apply(1968.0 / 1280.0)], "a third of a percent each time");
    }

    #[test]
    fn it_starts_at_five_percent_and_stops_below_three() {
        let start = Instant::now() + START_TIME;
        let mut now = start;
        let mut up = ready(now);
        let mut at = |up: &mut Upscaler, width: i64| {
            up.set_shown(Some((width, width * 9 / 16)));
            let first = up.step(now);
            now += SETTLE;
            first.or(up.step(now))
        };
        assert_eq!(at(&mut up, 1330), None, "1.039: too little to start");
        assert_eq!(up.status(), RtxStatus::NotNeeded);
        assert_eq!(at(&mut up, 1344), Some(Step::Apply(1.05)));
        up.set_output_width(1344);
        assert_eq!(at(&mut up, 1325), Some(Step::Apply(1325.0 / 1280.0)), "1.035: still used");
        assert_eq!(up.status(), RtxStatus::Active);
        assert_eq!(at(&mut up, 1310), Some(Step::Remove), "1.023");
        assert_eq!(at(&mut up, 1330), None, "and has to reach the start again");
    }

    #[test]
    fn a_refused_change_takes_the_old_filter_away() {
        // libmpv keeps the filter it has when it refuses the one that should replace it.
        let now = Instant::now() + START_TIME;
        let mut up = running(now);
        up.set_shown(Some((2560, 1440)));
        assert_eq!(up.step(now + SETTLE), None);
        assert_eq!(up.step(now + SETTLE * 2), Some(Step::Apply(2.0)));
        up.refused();
        assert_eq!(up.step(now + SETTLE * 2), Some(Step::Remove), "at once");
        assert_eq!((up.step(now + SETTLE * 3), up.status()), (None, RtxStatus::Failed), "and not again");

        let mut up = running(now);
        up.refused();
        assert!(up.new_file(), "also if the next file is faster");
    }

    #[test]
    fn a_refusal_that_arrives_late_does_not_count_for_the_next_file() {
        let now = Instant::now() + START_TIME;
        let mut up = running(now);
        up.new_file();
        up.refused();
        up.file_loaded();
        assert_eq!(up.step(now + SETTLE), Some(Step::Check));
        up.found(Finding::Works);
        assert_eq!(up.step(now + SETTLE), None);
        assert_eq!(up.step(now + SETTLE * 2), Some(Step::Apply(1.5)));
    }

    #[test]
    fn switching_it_off_takes_the_filter_away_at_once() {
        let now = Instant::now();
        let mut up = running(now);
        up.set_wanted(false);
        assert_eq!(up.step(now + SETTLE), Some(Step::Remove));
        assert_eq!((up.step(now + SETTLE), up.status()), (None, RtxStatus::Off));
    }

    #[test]
    fn the_next_file_starts_without_the_old_filter() {
        let now = Instant::now();
        let mut up = running(now);
        assert!(up.new_file());
        assert_eq!((up.step(now + SETTLE), up.status()), (None, RtxStatus::NotNeeded));
        assert!(!up.new_file(), "there is none any more");
        up.file_loaded();
        up.set_video(Some(video(640, 360)));
        let later = now + SETTLE * 2;
        assert_eq!(up.step(later), Some(Step::Check), "the driver may have been changed");
        assert_eq!(up.step(later), None);
        assert_eq!(up.step(later + SETTLE), Some(Step::Apply(3.0)), "the last finding counts until then");
    }

    #[test]
    fn the_next_file_may_have_the_same_size() {
        let now = Instant::now();
        let mut up = running(now);
        up.new_file();
        up.file_loaded();
        // libmpv has nothing new to say about the sizes.
        let later = now + SETTLE * 2;
        assert_eq!(up.step(later), Some(Step::Check));
        assert_eq!(up.step(later), None);
        assert_eq!(up.step(later + SETTLE), Some(Step::Apply(1.5)));
    }

    #[test]
    fn a_filter_that_fails_is_given_up_until_the_next_file() {
        let now = Instant::now();
        let mut up = running(now);
        up.set_output_width(1280);
        assert_eq!(up.step(now + START_TIME * 2), Some(Step::Remove));
        assert_eq!((up.step(now + START_TIME * 3), up.status()), (None, RtxStatus::Failed));

        let mut up = running(now);
        up.refused();
        assert_eq!((up.step(now + START_TIME), up.status()), (Some(Step::Remove), RtxStatus::Failed));
        up.new_file();
        up.file_loaded();
        assert_eq!(up.step(now + START_TIME), Some(Step::Check));
    }

    #[test]
    fn switched_off_in_the_nvidia_app_while_playing_ends_it() {
        let now = Instant::now();
        let mut up = running(now);
        up.may_have_changed();
        assert_eq!(up.step(now + SETTLE), Some(Step::Check));
        assert_eq!(up.status(), RtxStatus::Active, "until the check says otherwise");
        up.found(Finding::OffInDriver);
        assert_eq!(up.step(now + SETTLE), Some(Step::Remove));
        assert_eq!(up.status(), RtxStatus::OffInDriver);
        up.may_have_changed();
        assert_eq!(up.step(now + SETTLE), Some(Step::Check), "and it may be switched on again");
    }

    #[test]
    fn hdr_and_unusual_formats_are_left_alone() {
        let now = Instant::now();
        let hdr = VideoParams { gamma: "pq".to_owned(), format: "p010".to_owned(), ..video(1280, 720) };
        let full_colour = VideoParams { format: "yuv444p".to_owned(), ..video(1280, 720) };
        for strange in [hdr, full_colour] {
            let mut up = Upscaler::default();
            up.set_wanted(true);
            up.set_video(Some(strange));
            up.set_shown(Some((1920, 1080)));
            assert_eq!((up.step(now), up.status()), (None, RtxStatus::NotForThisVideo));
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_test_picture_has_the_right_size_and_some_edges() {
        let picture = gpu::test_picture(64, 36);
        assert_eq!(picture.len(), 64 * 36 * 3 / 2);
        assert!(picture[..64].contains(&210) && picture[..64].contains(&40));
    }

    /// Asks the graphics card of this PC. It cannot know the right answer, so it only prints it.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs a graphics card; prints what it finds"]
    fn the_real_check_gives_an_answer() {
        let start = Instant::now();
        let finding = check();
        println!("{finding:?} after {:?}", start.elapsed());
        assert_ne!(finding, Finding::Failed);
    }
}
