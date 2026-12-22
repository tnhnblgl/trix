//! Manual async hardware H.264 encoder MFT (Phase 5b).
//!
//! The replay ring needs the *encoded packets themselves* — something the
//! SinkWriter never exposes. This module drives the hardware encoder MFT
//! directly: NV12 D3D11 textures in, H.264 access units (with timestamps and
//! keyframe flags) out. Enumeration is pinned to the capture adapter's LUID
//! so hybrid-GPU machines encode where the frames already live.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEventGenerator, IMFMediaType,
    IMFSample, IMFTransform, METransformHaveOutput, METransformNeedInput, MF_E_NO_EVENTS_AVAILABLE,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT,
    MF_LOW_LATENCY, MF_MT_MPEG_SEQUENCE_HEADER, MF_TRANSFORM_ASYNC_UNLOCK, MFCreateAttributes,
    MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateSample, MFMediaType_Video,
    MFSampleExtension_CleanPoint, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_MESSAGE_COMMAND_DRAIN,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MFTEnum2, MFVideoFormat_H264, MFVideoFormat_NV12,
};
use windows::core::Interface;

use crate::blocked::Blocked;
use crate::encode::mf::{
    RecorderSettings, apply_rate_control, mft_name, set_codec_u32, video_type,
};
use windows::Win32::Media::MediaFoundation::{CODECAPI_AVEncMPVGOPSize, ICodecAPI};

/// Keyframe interval for the replay encoder, in frames — one second's worth.
///
/// A named function rather than an inline `fps.max(1)` so there is something a
/// test can actually break. The two failures worth guarding are a hardcoded
/// interval (which stops tracking `fps` and makes the ring overshoot again at
/// any other frame rate) and a zero, which means "driver default" on some
/// encoders and "every frame is a keyframe" on others.
fn gop_size(fps: u32) -> u32 {
    fps.max(1)
}

/// One encoded H.264 access unit, CPU-resident (the only pixels-derived bytes
/// that ever touch system RAM in the replay pipeline).
#[derive(Clone)]
pub struct EncodedPacket {
    pub pts_100ns: i64,
    pub duration_100ns: i64,
    pub keyframe: bool,
    pub data: Vec<u8>,
}

pub struct H264Encoder {
    // Before `mft`, whose end has to be the encoder's last reference.
    events: IMFMediaEventGenerator,
    mft: Mft,
    /// NeedInput credits granted by the MFT that we haven't spent yet.
    input_credits: u32,
    /// The MFT's friendly name, e.g. "Intel® Quick Sync Video H.264 Encoder MFT".
    /// Reported in `status` and stamped into every clip's metadata.
    name: String,
    pub frames_in: u64,
    pub packets_out: u64,
}

impl Drop for H264Encoder {
    /// Never shut it down with pictures inside. NVIDIA's encoder finishes them
    /// on a thread of its own, which does not keep the encoder alive: when that
    /// thread came back the encoder was gone, and the recorder crashed. It
    /// happened about once in a hundred times that recording was stopped a
    /// moment after it had begun. Telling the encoder to drain or to flush does
    /// not help, because it answers before that thread is done.
    fn drop(&mut self) {
        if !self.finish() {
            tracing::warn!(
                pictures = self.frames_in.saturating_sub(self.packets_out),
                "the encoder is shut down with pictures still inside"
            );
        }
    }
}

/// How long the pictures inside an encoder may take to come out at its end.
/// They need a few milliseconds; only a GPU that hangs needs more than this.
const LONGEST_FINISH: Duration = Duration::from_millis(500);

/// After this long it is told that no more pictures will come, for an encoder
/// that keeps the last ones back until then.
const PATIENCE: Duration = Duration::from_millis(100);

/// The transform of a hardware encoder, and what made it.
struct Mft {
    transform: IMFTransform,
    /// Kept solely for `ShutdownObject`.
    activate: IMFActivate,
}

impl Drop for Mft {
    /// `IMFActivate::ActivateObject` must be paired with `ShutdownObject`.
    /// Dropping the `IMFTransform` only releases *our* reference: a hardware
    /// MFT keeps its D3D device reference, its async work queue and its driver
    /// allocations alive until the activate is shut down. Without this, every
    /// arm/disarm cycle left ~50 MB of GPU memory, one Media Foundation
    /// work-queue thread and ~37 handles behind for the life of the process.
    fn drop(&mut self) {
        // Best effort: a failure here is not actionable by the caller, and a
        // disarm must not fail because teardown was untidy.
        if let Err(e) = unsafe { self.activate.ShutdownObject() } {
            tracing::warn!("encoder MFT ShutdownObject failed: {e}");
        }
        // The thread that announced the last picture may still be on its way
        // out of the encoder, and the last reference goes after this.
        std::thread::sleep(Duration::from_millis(10));
    }
}

// SAFETY: same contract as MfRecorder — the encoder is moved into the capture
// thread and driven from one thread at a time; the D3D device it touches has
// multithread protection enabled.
unsafe impl Send for H264Encoder {}

impl H264Encoder {
    pub fn new(
        device: &ID3D11Device,
        manager: &IMFDXGIDeviceManager,
        settings: &RecorderSettings,
    ) -> Result<Self> {
        crate::encode::mf::ensure_mf_started()?;
        unsafe {
            // From here on every way out shuts it down, a failed start too.
            let (mft, name) = activate_hardware_encoder(device)?;
            let transform = &mft.transform;

            // Async MFTs refuse ProcessInput/Output until unlocked.
            let attrs = transform.GetAttributes().context("MFT attributes")?;
            attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            // No B-frames/lookahead: smaller internal surface pool, 1-in-1-out.
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);

            transform
                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
                .context("MFT SET_D3D_MANAGER")?;

            // Encoders require output type before input type.
            let out_type = video_type(settings, &MFVideoFormat_H264, true)?;
            transform.SetOutputType(0, &out_type, 0).context("SetOutputType(H264)")?;
            let in_type = video_type(settings, &MFVideoFormat_NV12, false)?;
            transform.SetInputType(0, &in_type, 0).context("SetInputType(NV12)")?;

            // Force the rate-control mode + bitrate ceiling now, before
            // streaming — the media-type hint alone lets AMF overshoot ~4×,
            // which would also blow the replay ring's RAM budget.
            apply_rate_control(transform, settings);

            // Pin the GOP to one second of frames (spec §6.3). Two things
            // depend on it: fast-mode trim snaps the in/out handles to
            // keyframes, so a 1 s GOP caps snap error at ~1 s; and the replay
            // ring starts at the previous keyframe, so an unpinned GOP made a
            // configured 20 s ring hand back 21.4 s and report
            // `ring_seconds_used` above `ring_seconds_total` — an invariant
            // violation the UI's progress bar divides by.
            //
            // Deliberately NOT inside `apply_rate_control`: that function is
            // shared with `MfRecorder` (`mf.rs`), the `trix record` path, whose
            // output §6.3 does not cover and whose long GOP is correct for a
            // file written straight to disk rather than held in a ring.
            //
            // Best-effort, like every other codec property here: an encoder
            // that rejects it keeps running on its default GOP. `max(1)` because
            // a zero GOP means "driver default" on some encoders and
            // "every frame is a keyframe" on others — either would silently
            // undo this.
            if let Ok(codec) = transform.cast::<ICodecAPI>() {
                set_codec_u32(
                    &codec,
                    &CODECAPI_AVEncMPVGOPSize,
                    gop_size(settings.fps),
                    "GOP size",
                );
            }

            let info = transform.GetOutputStreamInfo(0)?;
            if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                bail!("hardware encoder does not provide output samples (unexpected)");
            }

            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;

            let events: IMFMediaEventGenerator =
                transform.cast().context("encoder MFT is not async")?;

            Ok(Self { events, mft, input_credits: 0, name, frames_in: 0, packets_out: 0 })
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Pumps the MFT event queue: collects NeedInput credits and drains every
    /// available output packet into `sink`.
    pub fn pump(&mut self, sink: &mut impl FnMut(EncodedPacket)) -> Result<()> {
        loop {
            let event = unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) };
            let event = match event {
                Ok(e) => e,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(anyhow!("MFT event queue: {e}")),
            };
            let event_type = unsafe { event.GetType()? } as i32;
            if event_type == METransformNeedInput.0 {
                self.input_credits += 1;
            } else if event_type == METransformHaveOutput.0
                && let Some(packet) = self.drain_one()?
            {
                sink(packet);
            }
        }
    }

    /// True if the MFT can accept a frame right now.
    pub const fn ready_for_input(&self) -> bool {
        self.input_credits > 0
    }

    /// Submits one NV12 texture. Caller must check [`ready_for_input`] and
    /// drop the frame otherwise (backpressure = drop, never block).
    pub fn encode(&mut self, nv12: &ID3D11Texture2D, pts_100ns: i64, dur_100ns: i64) -> Result<()> {
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12, 0, false)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_100ns)?;
            sample.SetSampleDuration(dur_100ns)?;
            self.mft.transform.ProcessInput(0, &sample, 0).context("encoder ProcessInput")?;
        }
        self.input_credits = self.input_credits.saturating_sub(1);
        self.frames_in += 1;
        Ok(())
    }

    /// Waits until every picture that went in has come out, and says whether
    /// they all did. Nobody gets them any more.
    fn finish(&mut self) -> bool {
        let began = Instant::now();
        let mut told = false;
        while self.packets_out < self.frames_in {
            // An encoder that reports an error gets the time to end its work
            // as well.
            let _ = self.pump(&mut |_| {});
            if began.elapsed() > LONGEST_FINISH {
                return false;
            }
            if !told && began.elapsed() > PATIENCE {
                told = true;
                let _ = unsafe { self.mft.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0) };
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    fn drain_one(&mut self) -> Result<Option<EncodedPacket>> {
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER::default()];
        let mut status = 0u32;
        let result = unsafe { self.mft.transform.ProcessOutput(0, &mut buffers, &mut status) };
        let [buffer] = &mut buffers;
        let sample = unsafe { std::mem::ManuallyDrop::take(&mut buffer.pSample) };
        let events = unsafe { std::mem::ManuallyDrop::take(&mut buffer.pEvents) };
        drop(events);
        match result {
            Ok(()) => {
                let Some(sample) = sample else { return Ok(None) };
                let packet = unsafe { packet_from_sample(&sample)? };
                self.packets_out += 1;
                Ok(Some(packet))
            }
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                // The MFT finalized its real output type (now carrying the
                // sequence header). Accept it; the pending output will be
                // re-announced with a fresh METransformHaveOutput event.
                unsafe {
                    let new_type = self.mft.transform.GetOutputAvailableType(0, 0)?;
                    self.mft.transform.SetOutputType(0, &new_type, 0)?;
                }
                Ok(None)
            }
            Err(e) => Err(anyhow!("encoder ProcessOutput: {e}")),
        }
    }

    /// A copy of the encoder's *negotiated* output type, guaranteed to carry
    /// the H.264 sequence header — exactly what the clip muxer must declare
    /// as its input for passthrough. Falls back to scanning `first_keyframe`
    /// for SPS/PPS if the MFT didn't publish the header on the type.
    pub fn mux_input_type(&self, first_keyframe: Option<&[u8]>) -> Result<IMFMediaType> {
        unsafe {
            let current = self.mft.transform.GetOutputCurrentType(0).context("output type")?;
            let copy = MFCreateMediaType()?;
            current.CopyAllItems(&copy).context("CopyAllItems")?;
            if copy.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).unwrap_or(0) == 0 {
                let header = first_keyframe
                    .and_then(extract_sps_pps)
                    .ok_or_else(|| anyhow!("no sequence header available for mux"))?;
                copy.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &header)?;
            }
            Ok(copy)
        }
    }
}

unsafe fn packet_from_sample(sample: &IMFSample) -> Result<EncodedPacket> {
    unsafe {
        let pts_100ns = sample.GetSampleTime().unwrap_or(0);
        let duration_100ns = sample.GetSampleDuration().unwrap_or(0);
        let keyframe = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) == 1;
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data_ptr = std::ptr::null_mut();
        let mut length = 0u32;
        buffer.Lock(&mut data_ptr, None, Some(&mut length))?;
        let data = std::slice::from_raw_parts(data_ptr, length as usize).to_vec();
        buffer.Unlock()?;
        Ok(EncodedPacket { pts_100ns, duration_100ns, keyframe, data })
    }
}

/// Scans an annex-B access unit for SPS (type 7) and PPS (type 8) NALs and
/// returns them concatenated with 4-byte start codes.
fn extract_sps_pps(au: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut found_sps = false;
    let mut found_pps = false;
    let mut i = 0;
    while i + 4 < au.len() {
        let (start, code_len) = if au[i..].starts_with(&[0, 0, 0, 1]) {
            (i + 4, 4)
        } else if au[i..].starts_with(&[0, 0, 1]) {
            (i + 3, 3)
        } else {
            i += 1;
            continue;
        };
        // find next start code
        let mut end = au.len();
        let mut j = start;
        while j + 3 <= au.len() {
            if au[j..].starts_with(&[0, 0, 1]) || au[j..].starts_with(&[0, 0, 0, 1]) {
                end = if j > start && au[j - 1] == 0 { j - 1 } else { j };
                end = end.min(au.len());
                break;
            }
            j += 1;
        }
        let nal_type = au.get(start).map(|b| b & 0x1f);
        match nal_type {
            Some(7) => {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(&au[start..end]);
                found_sps = true;
            }
            Some(8) => {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(&au[start..end]);
                found_pps = true;
            }
            _ => {}
        }
        if found_sps && found_pps {
            return Some(out);
        }
        i = start.max(i + code_len);
        i = end.max(i);
    }
    None
}

/// The hardware encoder of the GPU that `device` belongs to, and its name.
fn activate_hardware_encoder(device: &ID3D11Device) -> Result<(Mft, String)> {
    unsafe {
        // Pin enumeration to the capture adapter so hybrid-GPU machines
        // encode on the GPU that already holds the frames (no PCIe copies).
        let luid = device
            .cast::<IDXGIDevice>()?
            .GetAdapter()?
            .GetDesc()
            .map(|d| d.AdapterLuid)
            .context("adapter desc")?;
        let mut luid_bytes = [0u8; 8];
        luid_bytes[..4].copy_from_slice(&luid.LowPart.to_le_bytes());
        luid_bytes[4..].copy_from_slice(&luid.HighPart.to_le_bytes());

        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.unwrap();
        attrs.SetBlob(&MFT_ENUM_ADAPTER_LUID, &luid_bytes)?;

        let input = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };

        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            Some(&attrs),
            &mut activates,
            &mut count,
        )
        .context("MFTEnum2")?;
        if count == 0 || activates.is_null() {
            return Err(Blocked::Encoder.into());
        }

        // Take ownership of the first (best) activate; free the rest + array.
        let mut chosen: Option<IMFActivate> = None;
        for i in 0..count as usize {
            let activate = std::ptr::read(activates.add(i));
            if i == 0 {
                chosen = activate;
            }
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(activates as *const _));
        let activate = chosen.ok_or_else(|| anyhow!("null encoder activate"))?;

        let name = mft_name(&activate).unwrap_or_else(|| "<unnamed>".into());
        tracing::info!(encoder = %name, "hardware H.264 MFT activated");

        let transform = activate.ActivateObject::<IMFTransform>().context("ActivateObject")?;
        Ok((Mft { transform, activate }, name))
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, D3D11CreateDevice,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    use super::*;

    /// The keyframe interval must track the configured frame rate, because it
    /// is what makes a `replay_seconds` ring come back at roughly
    /// `replay_seconds` (spec §6.3): the ring starts at the previous keyframe,
    /// so a GOP longer than a second is the overshoot.
    ///
    /// The interesting failure is not arithmetic — it is someone hardcoding
    /// 60, which looks correct on this machine and silently reintroduces the
    /// overshoot at 30 or 144 fps.
    #[test]
    fn the_keyframe_interval_is_one_second_at_any_frame_rate() {
        assert_eq!(gop_size(60), 60);
        assert_eq!(gop_size(30), 30, "a hardcoded 60 would pass at 60 fps and fail here");
        assert_eq!(gop_size(144), 144);
    }

    /// Zero is the one value that must never reach the encoder: it means
    /// "driver default" on some and "all-intra" on others, either of which
    /// undoes the pin without any error being reported — `set_codec_u32` is
    /// best-effort and logs nothing on success.
    #[test]
    fn a_zero_frame_rate_never_reaches_the_encoder_as_a_zero_gop() {
        assert_eq!(gop_size(0), 1);
    }

    const SETTINGS: RecorderSettings = RecorderSettings {
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_bps: 20_000_000,
        max_bitrate_bps: 30_000_000,
        rate_control: crate::config::RateControl::PeakVbr,
        with_audio: false,
    };

    /// A device on every GPU of this computer that has a hardware encoder.
    fn gpus() -> Vec<(String, ID3D11Device)> {
        crate::encode::mf::ensure_mf_started().expect("MFStartup");
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.expect("DXGI factory");
        let adapters = (0..).map_while(|n| unsafe { factory.EnumAdapters1(n) }.ok());
        let found: Vec<_> = adapters
            .filter_map(|adapter| {
                let mut device = None;
                unsafe {
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        None,
                    )
                }
                .ok()?;
                let device = device?;
                let (_mft, encoder) = activate_hardware_encoder(&device).ok()?;
                Some((encoder, device))
            })
            .collect();
        assert!(!found.is_empty(), "this test needs a hardware encoder");
        found
    }

    fn handles() -> u32 {
        let mut n = 0u32;
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) }.expect("handle count");
        n
    }

    /// Attribution probe for the per-cycle handle leak, not an assertion about
    /// behaviour: it activates and shuts down the hardware MFT with *nothing*
    /// else attached — no D3D manager, no media types, no streaming messages,
    /// no frames. Whatever handles still accumulate here are the driver's
    /// activation cost, not something this crate's usage can give back.
    ///
    /// Lives inside the crate because `activate_hardware_encoder` is private,
    /// and stays `#[ignore]`d because it needs a real hardware encoder.
    #[test]
    #[ignore = "needs a real encoder; run with --ignored"]
    fn bare_mft_activation_cycles() {
        for (name, device) in gpus() {
            let mut samples = Vec::new();
            for _ in 0..8 {
                drop(activate_hardware_encoder(&device).expect("hardware encoder"));
                std::thread::sleep(Duration::from_millis(500));
                samples.push(handles());
            }
            println!("\n[bare MFT activation: {name}]");
            for (i, n) in samples.iter().enumerate() {
                println!("  after cycle {:<2} handles {n}", i + 1);
            }
            let span = (samples.len() - 1) as f64;
            println!(
                "  bare activation slope: {:.2} handles/cycle (excluding the first)",
                (f64::from(samples[samples.len() - 1]) - f64::from(samples[0])) / span
            );
        }
    }

    /// Lets go of encoders that still have pictures inside, the way a pause a
    /// moment after recording began does. What it guards against ends the
    /// whole test program, not this test: see `H264Encoder`'s `Drop`.
    ///
    /// `TRIX_ENCODERS` says how many. Without the wait in `Drop` the first
    /// fifty were always enough.
    #[test]
    #[ignore = "needs a real encoder; run with --ignored"]
    fn an_encoder_can_be_let_go_at_any_moment() {
        let encoders = std::env::var("TRIX_ENCODERS").ok().and_then(|n| n.parse().ok());
        for (name, device) in gpus() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: SETTINGS.width,
                Height: SETTINGS.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut picture = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut picture)) }.expect("picture");
            let picture = picture.expect("picture");

            let mut longest = Duration::ZERO;
            for n in 0..encoders.unwrap_or(300u64) {
                let manager = crate::encode::mf::create_device_manager(&device).expect("manager");
                let mut encoder = H264Encoder::new(&device, &manager, &SETTINGS).expect("encoder");
                while encoder.frames_in < n % 13 {
                    encoder.pump(&mut |_| {}).expect("pump");
                    if encoder.ready_for_input() {
                        let pts = encoder.frames_in as i64 * 166_667;
                        encoder.encode(&picture, pts, 166_667).expect("encode");
                    } else {
                        std::thread::yield_now();
                    }
                }
                std::thread::sleep(Duration::from_micros(n * 337 % 4_000));
                let began = Instant::now();
                drop(encoder);
                longest = longest.max(began.elapsed());
            }
            println!("{name}: the longest goodbye took {longest:?}");
            assert!(longest < LONGEST_FINISH, "{name} kept a picture: {longest:?}");
        }
    }
}
