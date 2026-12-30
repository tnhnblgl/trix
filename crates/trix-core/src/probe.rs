//! What this machine has: its monitors (DXGI) and its video encoders (Media
//! Foundation). The daemon's answer to `monitors.list` and `encoders.list`.

use anyhow::{Context, Result};
use serde::Serialize;
use windows::{
    Win32::{
        Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
            DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
            DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
            QueryDisplayConfig,
        },
        Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1},
        Media::MediaFoundation::{
            IMFActivate, MF_API_VERSION, MF_SDK_VERSION, MFMediaType_Video, MFSTARTUP_NOSOCKET,
            MFShutdown, MFStartup, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE,
            MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_REGISTER_TYPE_INFO, MFTEnumEx,
            MFVideoFormat_AV1, MFVideoFormat_H264, MFVideoFormat_HEVC,
        },
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
    },
    core::GUID,
};
use windows_capture::monitor::Monitor;

use crate::encode::mf::mft_name;

/// One desktop-attached monitor, in the same index order `monitor_index` uses.
///
/// [`Self::index`] is a position in [`monitors`]'s list, counting only
/// desktop-attached outputs across every adapter in DXGI's order — which is
/// exactly what `config.monitor_index` selects. The recorder gets to the same
/// screen through [`screen`].
#[derive(Debug, Clone, Serialize)]
pub struct MonitorInfo {
    pub index: u32,
    pub name: String,
    /// What the maker calls it, "DELL U2720Q". Empty when Windows does not
    /// know, and in [`monitors`]'s list.
    pub model: String,
    /// A laptop's own screen. Its model, if there is one, is the part number of
    /// the panel, which tells nobody anything. Not known in [`monitors`]'s list.
    pub built_in: bool,
    pub width: i32,
    pub height: i32,
    pub left: i32,
    pub top: i32,
    pub adapter: String,
}

/// Every desktop-attached monitor, flat, in `config.monitor_index` order.
///
/// Counted across the adapters and not per adapter: the index is what a user
/// picks in settings, so a second GPU's first screen must not be "monitor 0"
/// all over again.
pub fn monitors() -> Result<Vec<MonitorInfo>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }?;

    let mut found = Vec::new();
    let mut adapter_index = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapter_index) } {
        let description = wide_to_string(&unsafe { adapter.GetDesc1() }?.Description);

        let mut output_index = 0u32;
        while let Ok(output) = unsafe { adapter.EnumOutputs(output_index) } {
            let desc = unsafe { output.GetDesc() }?;
            if desc.AttachedToDesktop.as_bool() {
                let r = desc.DesktopCoordinates;
                found.push(MonitorInfo {
                    index: found.len() as u32,
                    name: wide_to_string(&desc.DeviceName),
                    model: String::new(),
                    built_in: false,
                    width: r.right - r.left,
                    height: r.bottom - r.top,
                    left: r.left,
                    top: r.top,
                    adapter: description.clone(),
                });
            }
            output_index += 1;
        }
        adapter_index += 1;
    }

    Ok(found)
}

/// [`monitors`], with each monitor's model, and with `width`/`height` replaced
/// by its actual display mode instead of DXGI's DPI-virtualised desktop
/// rectangle.
///
/// `DesktopCoordinates` is scaled by the display's DPI setting — a 1920x1200
/// screen at 125% enumerates as 1536x960 — while the capture path sizes its
/// encoder from `Monitor::width()`/`height()` (`EnumDisplaySettingsW`) and
/// records real pixels. A settings dropdown fed the DXGI numbers would offer a
/// resolution no clip ever comes out at.
///
/// DXGI still supplies enumeration order, index, device name, adapter, and
/// position; only the size comes from the display mode, and the model from the
/// display configuration. `Trix.exe` is DPI-aware, so there DXGI speaks of real
/// pixels as well, and the positions go with the sizes. In a process that is
/// not, like the tests of this crate, they do not.
///
/// A monitor that fails to resolve keeps its DXGI size and is **not** dropped:
/// a shorter list would silently renumber every `monitor_index` after it, which
/// would repoint a user's configured screen.
pub fn monitors_true_pixels() -> Result<Vec<MonitorInfo>> {
    let mut found = monitors()?;
    let described = described();
    for info in &mut found {
        if let Some(known) = described.iter().find(|known| known.device == info.name) {
            info.model.clone_from(&known.model);
            info.built_in = known.built_in;
        }
        match named(&info.name).and_then(|screen| Ok((screen.width()?, screen.height()?))) {
            Ok((w, h)) => {
                info.width = w as i32;
                info.height = h as i32;
            }
            Err(e) => tracing::warn!(
                index = info.index,
                error = %e,
                "monitor did not resolve to a display mode; keeping the DXGI size"
            ),
        }
    }
    Ok(found)
}

/// The screen that `monitor_index` names, as windows-capture knows it.
///
/// It is found by its device name, `\\.\DISPLAY1`, which is the same to both.
/// Its place in the list is not: DXGI puts the main screen first, while
/// `EnumDisplayMonitors`, by which windows-capture counts, promises no order. By
/// the number alone another screen than the chosen one could be recorded.
pub(crate) fn screen(monitor_index: u32) -> Result<Monitor> {
    let listed = monitors()?;
    let info = listed
        .get(monitor_index as usize)
        .with_context(|| format!("DXGI reports {} desktop-attached monitor(s)", listed.len()))?;
    named(&info.name)
}

fn named(device: &str) -> Result<Monitor> {
    Monitor::enumerate()?
        .into_iter()
        .find(|screen| screen.device_name().is_ok_and(|name| name == device))
        .with_context(|| format!("Windows has no screen {device}"))
}

/// What the display configuration of Windows says about one screen.
struct Described {
    /// `\\.\DISPLAY1`, as DXGI calls it too.
    device: String,
    model: String,
    built_in: bool,
}

/// None of them if Windows does not answer. They go by their numbers then.
fn described() -> Vec<Described> {
    let (mut path_count, mut mode_count) = (0, 0);
    let flags = QDC_ONLY_ACTIVE_PATHS;
    if unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) }.is_err() {
        return Vec::new();
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    let asked = unsafe {
        QueryDisplayConfig(
            flags,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    };
    if asked.is_err() {
        return Vec::new();
    }
    paths.truncate(path_count as usize);
    paths.iter().filter_map(describe).collect()
}

fn describe(path: &DISPLAYCONFIG_PATH_INFO) -> Option<Described> {
    let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        size: size_of_val(&source) as u32,
        adapterId: path.sourceInfo.adapterId,
        id: path.sourceInfo.id,
    };
    let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    target.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        size: size_of_val(&target) as u32,
        adapterId: path.targetInfo.adapterId,
        id: path.targetInfo.id,
    };
    // Each of them fills in what follows its header, and answers 0 for success.
    let told = unsafe {
        DisplayConfigGetDeviceInfo((&raw mut source).cast()) == 0
            && DisplayConfigGetDeviceInfo((&raw mut target).cast()) == 0
    };
    told.then(|| Described {
        device: wide_to_string(&source.viewGdiDeviceName),
        model: wide_to_string(&target.monitorFriendlyDeviceName).trim().to_string(),
        built_in: [
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
        ]
        .contains(&target.outputTechnology),
    })
}

fn wide_to_string(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

// ---------------------------------------------------------------------------
// Hardware encoders (Media Foundation)
// ---------------------------------------------------------------------------

const MF_VERSION: u32 = (MF_SDK_VERSION << 16) | MF_API_VERSION;

/// One encoder MFT, as offered to the settings UI.
#[derive(Debug, Clone, Serialize)]
pub struct EncoderInfo {
    /// `"H.264"`, `"HEVC"`, or `"AV1"`.
    pub codec: String,
    pub name: String,
    /// False only for the software fallback, which is enumerated at all only
    /// when the machine offers no hardware encoder for any codec.
    pub hardware: bool,
}

/// The codecs that are looked for, in the order they are listed.
const CODECS: [(&str, GUID); 3] =
    [("H.264", MFVideoFormat_H264), ("HEVC", MFVideoFormat_HEVC), ("AV1", MFVideoFormat_AV1)];

/// Every encoder MFT the machine offers, hardware first.
///
/// The software fallback is enumerated only when *no* codec has a hardware
/// encoder.
pub fn encoders() -> Result<Vec<EncoderInfo>> {
    // COM outermost, Media Foundation inside it, each balanced on every path.
    // The `?` here is what makes the pairing correct rather than merely
    // symmetrical: `HRESULT::ok()` treats `S_OK` *and* `S_FALSE` as success,
    // and those are exactly the two returns that incremented this thread's
    // initialization count and therefore owe a `CoUninitialize`. The one
    // return that must **not** be paired — `RPC_E_CHANGED_MODE`, meaning the
    // thread is already in a single-threaded apartment and this call did
    // nothing — is a failure HRESULT, so it leaves through the `?` above the
    // uninitialize instead of through it.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().context("CoInitializeEx failed")?;

    // Whichever way the enumeration went: `encoders.list` is answered on a
    // long-lived daemon that a UI can call as often as it likes, and each
    // unbalanced call would bump the calling session thread's COM count for the
    // life of that connection.
    let found = enumerate_with_media_foundation();
    unsafe { CoUninitialize() };
    found
}

/// [`encoders`]'s body between `MFStartup` and `MFShutdown`, split out so the
/// startup is paired by function scope rather than by a reader tracking two
/// early returns. The caller owns the COM half of the same pattern.
fn enumerate_with_media_foundation() -> Result<Vec<EncoderInfo>> {
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.context("MFStartup failed")?;

    let found = enumerate_encoders();
    let shutdown = unsafe { MFShutdown() }.context("MFShutdown failed");

    let found = found?;
    shutdown?;
    Ok(found)
}

fn enumerate_encoders() -> Result<Vec<EncoderInfo>> {
    let mut found = Vec::new();
    for (codec, subtype) in CODECS {
        for name in enum_encoders(subtype, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER)? {
            found.push(EncoderInfo { codec: codec.to_string(), name, hardware: true });
        }
    }

    // Everything pushed above is hardware, so an empty list here *is* "no
    // hardware encoder on this machine".
    if found.is_empty() {
        let software =
            enum_encoders(MFVideoFormat_H264, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER)?;
        for name in software {
            found.push(EncoderInfo { codec: "H.264".to_string(), name, hardware: false });
        }
    }
    Ok(found)
}

/// Returns the friendly names of encoder MFTs producing `subtype` video.
fn enum_encoders(
    subtype: GUID,
    flags: windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG,
) -> Result<Vec<String>> {
    let output_type =
        MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype };

    let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            None,
            Some(&output_type),
            &mut activates,
            &mut count,
        )
    }
    .context("MFTEnumEx failed")?;

    let mut names = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        // Take ownership so the interface is released when dropped.
        let activate = unsafe { std::ptr::read(activates.add(i)) };
        if let Some(activate) = activate {
            names.push(mft_name(&activate).unwrap_or_else(|| "<unnamed encoder>".into()));
        }
    }
    if !activates.is_null() {
        unsafe { CoTaskMemFree(Some(activates as *const _)) };
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `config.monitor_index` is a *position in this list*, so the list has to
    /// be positions: zero-based, dense, no gaps. A settings dropdown binds
    /// `MonitorInfo::index` straight to that config key.
    #[test]
    fn monitors_are_indexed_from_zero_without_gaps() {
        let monitors = monitors().expect("DXGI monitor enumeration must succeed");
        assert!(!monitors.is_empty(), "a machine running this test has a desktop attached");

        for (position, monitor) in monitors.iter().enumerate() {
            assert_eq!(
                monitor.index as usize, position,
                "monitor indices are positions in this list, not DXGI output ordinals"
            );
            assert!(monitor.width > 0 && monitor.height > 0, "monitor {position} has no size");
            assert!(!monitor.name.is_empty(), "monitor {position} has no device name");
            assert!(!monitor.adapter.is_empty(), "monitor {position} names no adapter");
        }
    }

    /// Resolving real sizes must not disturb the enumeration itself.
    ///
    /// A monitor whose display mode cannot be read is deliberately kept at its
    /// DXGI size rather than dropped, because a shorter list silently renumbers
    /// every `monitor_index` after it and repoints the user's configured screen.
    /// That is what this test guards.
    ///
    /// It deliberately does **not** claim to guard the sizes: the `>=` below
    /// holds when the two are equal, so it still passes against a
    /// `monitors_true_pixels` that does nothing at all — verified by making it
    /// a passthrough, which this test survived and
    /// `published_sizes_match_what_the_engine_would_capture` caught. That one is
    /// the real guard; this one covers the list shape.
    #[test]
    fn resolving_real_sizes_preserves_the_enumeration() {
        let virtualised = monitors().expect("DXGI monitor enumeration must succeed");
        let real = monitors_true_pixels().expect("same enumeration, real sizes");
        assert_eq!(real.len(), virtualised.len(), "the two must enumerate identically");

        for (r, v) in real.iter().zip(virtualised.iter()) {
            assert_eq!(r.index, v.index, "order and index must be preserved");
            assert_eq!(r.name, v.name, "only the size and the model may differ");
            assert!(
                r.width >= v.width && r.height >= v.height,
                "DPI scaling only ever shrinks what DXGI reports: real {}x{} vs dxgi {}x{}",
                r.width,
                r.height,
                v.width,
                v.height
            );
        }
    }

    /// What the fix is actually for: the size `monitors.list` publishes must be
    /// the size the engine captures at. `replay.rs` sizes the encoder from
    /// `Monitor::width()`/`height()`, so a dropdown offering anything else is
    /// offering a resolution no clip will ever come out at.
    #[test]
    fn published_sizes_match_what_the_engine_would_capture() {
        for info in monitors_true_pixels().expect("enumeration must succeed") {
            let monitor = screen(info.index).expect("the engine resolves this same index");
            let (w, h) = (monitor.width().expect("width"), monitor.height().expect("height"));
            assert_eq!(
                (info.width, info.height),
                (w as i32, h as i32),
                "monitor {} is published at {}x{} but captured at {w}x{h}",
                info.index,
                info.width,
                info.height
            );
        }
    }

    /// The screen that `monitors()` lists and the one the engine captures have
    /// to be the same one, or the settings dropdown silently points at the wrong
    /// screen. The two come from genuinely different walks: DXGI goes adapter by
    /// adapter and output by output, the main screen first, while
    /// windows-capture's `Monitor::enumerate` is `EnumDisplayMonitors` order.
    /// Nothing guarantees they agree, and [`screen`] does not count on it.
    ///
    /// **Identity is compared by device name, not by size, and that is not the
    /// obvious choice — it is the correct one.** The two APIs report a
    /// different *unit*: DXGI's `DesktopCoordinates` is virtualized for a
    /// DPI-unaware process (this one), so a 1920x1200 panel at 125% scaling
    /// reads 1536x960, while `Monitor::width`/`height` call
    /// `EnumDisplaySettingsW`, which is never virtualized and reports the real
    /// 1920x1200. Asserting equal sizes therefore fails on every scaled display
    /// while proving nothing about ordering. `\\.\DISPLAY1` is the same string
    /// in both APIs, is what actually names a screen, and does not move when
    /// someone changes their scaling. The size relationship is still checked,
    /// as the uniform ratio it is.
    ///
    /// With a single screen every order is the same order. Then this says that
    /// the screen is found, and nothing about which one; it takes two of them,
    /// the second one being the main one, to see the difference.
    #[test]
    fn the_engine_gets_the_screen_that_was_listed() {
        let monitors = monitors().expect("DXGI monitor enumeration must succeed");
        assert!(screen(monitors.len() as u32).is_err(), "one past the end is not the last again");

        for info in &monitors {
            let captured = screen(info.index).unwrap_or_else(|e| {
                panic!("config.monitor_index {} is not found: {e}", info.index)
            });

            let device_name = captured.device_name().expect("windows-capture device name");
            assert_eq!(
                device_name, info.name,
                "config.monitor_index {} is {:?} to DXGI but {device_name:?} to windows-capture — \
                 the settings dropdown and the capture session disagree about which screen that is",
                info.index, info.name,
            );

            // Same panel, different unit. Cross-multiplied so this is a
            // comparison of shapes rather than of pixel counts, with a
            // tolerance because DPI virtualization rounds: 1920x1200 at 175%
            // reads 1097x617, whose ratio is a hair off 16:10.
            let width = captured.width().expect("windows-capture monitor width") as f64;
            let height = captured.height().expect("windows-capture monitor height") as f64;
            let physical = width / height;
            let logical = f64::from(info.width) / f64::from(info.height);
            assert!(
                (physical - logical).abs() < logical * 0.01,
                "config.monitor_index {} is {}x{} to DXGI and {width}x{height} to \
                 windows-capture — a uniform DPI scale would keep the aspect ratio, so these are \
                 not the same display",
                info.index,
                info.width,
                info.height,
            );
        }
    }

    /// Each description is put down to the screen of its device name, so those
    /// have to be DXGI's. Without a real display driver there are none.
    #[test]
    fn windows_describes_screens_of_the_list() {
        let monitors = monitors().expect("DXGI monitor enumeration must succeed");
        for known in described() {
            assert!(monitors.iter().any(|info| info.name == known.device), "{}", known.device);
        }
    }

    /// A settings dropdown shows these as they are.
    #[test]
    fn encoders_are_labelled_by_unpadded_codec() {
        let encoders = encoders().expect("Media Foundation encoder enumeration must succeed");

        for encoder in &encoders {
            assert_eq!(encoder.codec.trim(), encoder.codec, "codec labels carry no padding");
            assert!(
                CODECS.iter().any(|(codec, _)| *codec == encoder.codec),
                "unexpected codec label {:?}",
                encoder.codec
            );
            assert!(!encoder.name.is_empty(), "an encoder with no name is not selectable");
        }

        // The fallback is all-or-nothing: software entries exist only when the
        // machine offers no hardware encoder at all.
        if encoders.iter().any(|e| e.hardware) {
            assert!(
                encoders.iter().all(|e| e.hardware),
                "the software fallback must not be mixed in with hardware encoders"
            );
        }
    }
}
