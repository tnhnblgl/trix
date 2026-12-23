//! The programs that run right now, for the list a game is picked from, and what the
//! file of a program tells about it: its name and its picture. And Discord, to show a
//! post there.
//!
//! The recorder has no part in this. All it hears is which program was picked.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::RenderImage;
use image::RgbaImage;
use image::imageops::FilterType;
use trix_proto::{Game, Shared, same_program};
use windows::Win32::Foundation::{CloseHandle, FreeLibrary, HMODULE, HRSRC, HWND, LPARAM, TRUE};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::LibraryLoader::{
    EnumResourceNamesW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE,
    LoadLibraryExW, LoadResource, LockResource, SizeofResource,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyIcon, EnumWindows, FindWindowExW, GWL_EXSTYLE, GetIconInfo,
    GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, HICON, ICONINFO, IsWindowVisible,
    LR_DEFAULTCOLOR, RT_GROUP_ICON, RT_ICON, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

use crate::model::games;

/// All of it reads files, so nothing of it is for the thread that draws. The tests have
/// one that makes the programs up.
pub trait Programs: Send + Sync + 'static {
    /// Those with a window, the one in front first, each once. As they would come on
    /// the list of games.
    fn running(&self) -> Vec<Game>;

    /// The one in this file. `None` if that is no name of a file.
    fn in_file(&self, path: &Path) -> Option<Game>;

    /// Its picture. `size` is how large it is drawn, in pixels of the screen. `None` if
    /// it has none, or is not there any more.
    fn picture(&self, path: &Path, size: u32) -> Option<Arc<RenderImage>>;

    /// Opens Discord where this was posted. An error says why that is not possible.
    fn show_post(&self, post: &Shared) -> Result<(), String>;
}

pub struct OfWindows;

impl Programs for OfWindows {
    fn running(&self) -> Vec<Game> {
        let own = std::env::current_exe().ok().and_then(|own| exe_of(&own));
        let mut found: Vec<Game> = Vec::new();
        for window in windows().into_iter().filter(|window| is_open(*window)) {
            let Some(title) = title_of(window) else { continue };
            let Some(path) = path_of(window) else { continue };
            let Some(exe) = exe_of(&path) else { continue };
            // Windows itself, with the folders and the taskbar.
            let hidden = [Some("explorer.exe"), own.as_deref()];
            let known = found.iter().any(|game| game.is(&exe));
            if !known && !hidden.into_iter().flatten().any(|other| same_program(other, &exe)) {
                found.push(called(&path, exe, &title));
            }
        }
        found
    }

    fn in_file(&self, path: &Path) -> Option<Game> {
        Some(called(path, exe_of(path)?, ""))
    }

    fn picture(&self, path: &Path, size: u32) -> Option<Arc<RenderImage>> {
        // A game that somebody wrote into the file by hand may have none.
        if path.as_os_str().is_empty() {
            return None;
        }
        let picture = Library::open(path)?.icon(size)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(shrunk(picture, size))])))
    }

    fn show_post(&self, post: &Shared) -> Result<(), String> {
        trix_client::post::open(post)
    }
}

fn exe_of(path: &Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}

fn called(path: &Path, exe: String, title: &str) -> Game {
    let stem = path.file_stem().map(|stem| stem.to_string_lossy()).unwrap_or_default();
    let name = name_of(description(path).as_deref(), title, &stem);
    let path = path.to_string_lossy().into_owned();
    Game { name: name.unwrap_or_else(|| exe.clone()), exe, path, settings: Default::default() }
}

/// What a program is called: what its file says about itself, if that is a name. If not,
/// what stands on its window.
fn name_of(description: Option<&str>, title: &str, stem: &str) -> Option<String> {
    let written = |name: &&str| {
        // `cs2` in cs2.exe is no more than the name of the file. `Spotify` in Spotify.exe
        // is a name, and what stands on its window is a song.
        !same_program(name, stem)
            || (name.chars().any(char::is_uppercase)
                && name.chars().all(|letter| letter.is_alphabetic() || letter == ' '))
    };
    let description = description.map(str::trim).filter(|name| !is_what_it_is_made_with(name));
    let of_file = description.filter(written).and_then(games::name);
    of_file.or_else(|| games::name(title)).or_else(|| games::name(stem))
}

/// Many games are started by a program that somebody else wrote, and that says so.
fn is_what_it_is_made_with(name: &str) -> bool {
    const WHOLE: [&str; 6] = ["", "application", "electron", "game", "nw.js", "nwjs"];
    const PARTS: [&str; 10] = [
        "bootstrappackagedgame",
        "godot engine",
        "java platform",
        "java(tm)",
        "openjdk",
        "ue4game",
        "unity playback engine",
        "unity player",
        "unreal engine",
        "unrealgame",
    ];
    let name = name.to_lowercase();
    WHOLE.contains(&name.as_str()) || PARTS.iter().any(|part| name.contains(part))
}

// The windows.

/// All of them, the one in front first.
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn note(window: HWND, windows: LPARAM) -> BOOL {
        unsafe { (*(windows.0 as *mut Vec<HWND>)).push(window) };
        TRUE
    }
    let mut windows = Vec::new();
    let _ = unsafe { EnumWindows(Some(note), LPARAM(&raw mut windows as isize)) };
    windows
}

/// Whether somebody who looks at the taskbar would say that it is open.
fn is_open(window: HWND) -> bool {
    unsafe {
        let mut cloaked = 0u32;
        let to = (&raw mut cloaked).cast();
        // Windows keeps the windows of Store apps that nobody has opened in readiness.
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, to, size_of::<u32>() as u32);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        IsWindowVisible(window).as_bool() && cloaked == 0 && style & WS_EX_TOOLWINDOW.0 == 0
    }
}

fn title_of(window: HWND) -> Option<String> {
    let mut title = [0; 512];
    let length = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
    let title = String::from_utf16_lossy(title.get(..length)?);
    (!title.trim().is_empty()).then_some(title)
}

/// The program it belongs to.
fn path_of(window: HWND) -> Option<PathBuf> {
    let mut pid = 0;
    unsafe {
        // The frame around a Store app belongs to Windows, and the app to whoever owns the
        // window inside it. The recorder looks at it in the same way, or it would never
        // find a game that was picked here.
        let class = w!("Windows.UI.Core.CoreWindow");
        let inner = FindWindowExW(Some(window), None, class, PCWSTR::null());
        GetWindowThreadProcessId(inner.unwrap_or(window), Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        // The longest path Windows has.
        let mut path = vec![0u16; 32_768];
        let mut length = path.len() as u32;
        let buffer = PWSTR(path.as_mut_ptr());
        let asked = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer, &mut length);
        let _ = CloseHandle(process);
        asked.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(path.get(..length as usize)?)))
    }
}

// The file.

/// What a program says about itself in the properties of its file.
fn description(path: &Path) -> Option<String> {
    let path = HSTRING::from(path);
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 {
        return None;
    }
    // There are letters and numbers in it, and they want to lie at even addresses.
    let mut block = vec![0u32; size.div_ceil(4) as usize];
    unsafe { GetFileVersionInfoW(&path, None, size, block.as_mut_ptr().cast()) }.ok()?;
    // It is there once for every language, in the one of this Windows first, if that is
    // among them. Some files do not say which there are.
    let said = words(&block, r"\VarFileInfo\Translation").unwrap_or_default();
    let said = said.as_chunks::<2>().0.iter().map(|[language, page]| (*language, *page));
    let usual = [(0x0409, 1200), (0x0409, 1252), (0, 1200)];
    said.chain(usual).find_map(|(language, page)| {
        let place = format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription");
        let text = String::from_utf16_lossy(words(&block, &place)?);
        let text = text.split('\0').next().unwrap_or_default().trim().to_string();
        (!text.is_empty()).then_some(text)
    })
}

/// What stands at this place of the block Windows has read. All of it is letters, or
/// numbers that are as large as one.
fn words<'a>(block: &'a [u32], place: &str) -> Option<&'a [u16]> {
    let (mut start, mut length) = (std::ptr::null_mut(), 0);
    let found = unsafe {
        let block = block.as_ptr().cast();
        VerQueryValueW(block, &HSTRING::from(place), &mut start, &mut length)
    };
    if !found.as_bool() || start.is_null() {
        return None;
    }
    // The letters are counted, and the numbers of the languages are measured in bytes. The
    // file says how many there are, and it may be wrong.
    let count = if place.ends_with("Translation") { length / 2 } else { length };
    let whole = block.as_ptr_range();
    let begins = start as usize;
    let room = (whole.end as usize).checked_sub(begins)? / size_of::<u16>();
    if begins < whole.start as usize {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(start.cast(), room.min(count as usize)) })
}

/// A program as a file that things can be read from. Nothing of it runs.
struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.0) };
    }
}

impl Library {
    fn open(path: &Path) -> Option<Self> {
        let how = LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE;
        unsafe { LoadLibraryExW(&HSTRING::from(path), None, how) }.ok().map(Self)
    }

    fn read(&self, found: HRSRC) -> Option<&[u8]> {
        if found.is_invalid() {
            return None;
        }
        unsafe {
            let size = SizeofResource(Some(self.0), found) as usize;
            let start = LockResource(LoadResource(Some(self.0), found).ok()?);
            (!start.is_null()).then(|| std::slice::from_raw_parts(start.cast(), size))
        }
    }

    /// The picture Explorer shows for it, in whichever of its sizes comes closest.
    fn icon(&self, size: u32) -> Option<RgbaImage> {
        // The first one there is.
        unsafe extern "system" fn note(
            library: HMODULE,
            kind: PCWSTR,
            name: PCWSTR,
            found: isize,
        ) -> BOOL {
            unsafe { *(found as *mut HRSRC) = FindResourceW(Some(library), name, kind) };
            false.into()
        }
        let mut found = HRSRC::default();
        let to = &raw mut found as isize;
        let _ = unsafe { EnumResourceNamesW(Some(self.0), RT_GROUP_ICON, Some(note), to) };
        let number = closest(self.read(found)?, size)?;
        let name = PCWSTR(usize::from(number) as *const u16);
        let icon = self.read(unsafe { FindResourceW(Some(self.0), name, RT_ICON) })?;
        // As large as it is.
        let icon =
            unsafe { CreateIconFromResourceEx(icon, true, 0x0003_0000, 0, 0, LR_DEFAULTCOLOR) };
        let icon = icon.ok()?;
        let picture = drawn(icon);
        let _ = unsafe { DestroyIcon(icon) };
        picture
    }
}

/// The number of the icon in this group that is best for `size`: the next larger one,
/// or the largest there is. Of those, the one with the most colours.
fn closest(group: &[u8], size: u32) -> Option<u16> {
    let entries = group.get(6..)?.as_chunks::<14>().0.iter().map(|entry| {
        // One byte for the width, so 256 is 0.
        let width = if entry[0] == 0 { 256 } else { u32::from(entry[0]) };
        let colours = u16::from_le_bytes([entry[6], entry[7]]);
        (width, colours, u16::from_le_bytes([entry[12], entry[13]]))
    });
    let entries: Vec<_> = entries.collect();
    let large = entries.iter().filter(|(width, ..)| *width >= size).map(|(width, ..)| *width).min();
    let width = large.or_else(|| entries.iter().map(|(width, ..)| *width).max())?;
    let best = entries.iter().filter(|entry| entry.0 == width).max_by_key(|entry| entry.1)?;
    Some(best.2)
}

/// Its pixels, blue first, as Windows and gpui both have them.
fn drawn(icon: HICON) -> Option<RgbaImage> {
    let mut parts = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut parts) }.ok()?;
    let color = pixels(parts.hbmColor);
    let mask = pixels(parts.hbmMask);
    for part in [parts.hbmColor, parts.hbmMask].into_iter().filter(|part| !part.is_invalid()) {
        let _ = unsafe { DeleteObject(part.into()) };
    }
    let mut picture = color?;
    // Icons from before Windows XP say in a picture of their own what can be seen of them.
    if picture.pixels().all(|pixel| pixel[3] == 0) {
        for (pixel, hidden) in picture.pixels_mut().zip(mask?.pixels()) {
            pixel[3] = if hidden[0] == 0 { 255 } else { 0 };
        }
    }
    Some(picture)
}

fn pixels(of: HBITMAP) -> Option<RgbaImage> {
    let mut about = BITMAP::default();
    let to = (&raw mut about).cast();
    let known = unsafe { GetObjectW(of.into(), size_of::<BITMAP>() as i32, Some(to)) };
    let (width, height) = (u32::try_from(about.bmWidth).ok()?, u32::try_from(about.bmHeight).ok()?);
    if known == 0 || width == 0 || !(1..=1024).contains(&height) || width > 1024 {
        return None;
    }
    let mut picture = RgbaImage::new(width, height);
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: about.bmWidth,
            // From top to bottom.
            biHeight: -about.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let read = unsafe {
        let screen = CreateCompatibleDC(None);
        let to = Some(picture.as_mut_ptr().cast());
        let read = GetDIBits(screen, of, 0, height, to, &mut info, DIB_RGB_COLORS);
        let _ = DeleteDC(screen);
        read
    };
    (read == about.bmHeight).then_some(picture)
}

/// Smaller, if it is larger than needed. The graphics card would leave out pixels.
fn shrunk(mut picture: RgbaImage, size: u32) -> RgbaImage {
    if picture.width() <= size || size == 0 {
        return picture;
    }
    // What cannot be seen has a colour as well, mostly black. It must not get into what
    // can be seen beside it.
    for pixel in picture.pixels_mut() {
        let [colours @ .., seen] = &mut pixel.0;
        colours.iter_mut().for_each(|c| *c = (u16::from(*c) * u16::from(*seen) / 255) as u8);
    }
    let height = (picture.height() * size / picture.width()).max(1);
    let mut picture = image::imageops::resize(&picture, size, height, FilterType::CatmullRom);
    for pixel in picture.pixels_mut() {
        let [colours @ .., seen] = &mut pixel.0;
        let seen = u16::from(*seen).max(1);
        colours.iter_mut().for_each(|c| *c = (u16::from(*c) * 255 / seen).min(255) as u8);
    }
    picture
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(description: &str, title: &str, stem: &str) -> String {
        name_of(Some(description), title, stem).unwrap()
    }

    #[test]
    fn a_program_goes_by_the_name_a_person_would_give_it() {
        assert_eq!(named("Grand Theft Auto V", "FiveM", "GTA5"), "Grand Theft Auto V");
        // The name of the file is none, unless somebody wrote it like one.
        assert_eq!(named("cs2", "Counter-Strike 2", "cs2"), "Counter-Strike 2");
        assert_eq!(named("valheim", "Valheim ", "valheim"), "Valheim");
        let shipping = "VALORANT-Win64-Shipping";
        assert_eq!(named(shipping, "VALORANT  ", shipping), "VALORANT");
        assert_eq!(named("Spotify", "Somebody - A song", "Spotify"), "Spotify");
        assert_eq!(named("ROB RUN", "ROB RUN 0.2", "ROB RUN"), "ROB RUN");
        // Nor is the name of what the game was made with.
        for tool in ["OpenJDK Platform binary", "Java(TM) Platform SE binary", "Electron", " "] {
            assert_eq!(named(tool, "Minecraft 1.21.4", "javaw"), "Minecraft 1.21.4", "{tool}");
        }
        assert_eq!(named("BootstrapPackagedGame", "", "Palworld"), "Palworld");
        assert_eq!(name_of(None, "", "cs2").as_deref(), Some("cs2"));
        assert_eq!(name_of(None, "\u{1}", " "), None);
    }

    /// As in a file: 16, 32 with few colours, 32, 48 and 256 pixels.
    fn group() -> Vec<u8> {
        let mut group = vec![0, 0, 1, 0, 5, 0];
        for (width, colours, number) in
            [(16, 32, 1), (32, 8, 2), (32, 32, 3), (48, 32, 4), (0, 32, 5)]
        {
            group.extend([width, width, 0, 0, 1, 0, colours, 0, 0, 0, 0, 0, number, 0]);
        }
        group
    }

    #[test]
    fn the_icon_that_comes_closest_is_taken() {
        let group = group();
        for (size, number) in [(1, 1), (16, 1), (17, 3), (32, 3), (40, 4), (55, 5), (300, 5)] {
            assert_eq!(closest(&group, size), Some(number), "{size}");
        }
        // Whatever stands in a file, it does no harm.
        for broken in [&group[..0], &group[..5], &group[..6], &group[..19]] {
            assert_eq!(closest(broken, 32), None);
        }
    }

    /// What cannot be seen is black here. It must not darken what is beside it.
    #[test]
    fn a_smaller_picture_has_clean_edges() {
        let white = |x, _| if x < 21 { image::Rgba([255; 4]) } else { image::Rgba([0; 4]) };
        let small = shrunk(RgbaImage::from_fn(64, 64, white), 40);
        assert_eq!(small.dimensions(), (40, 40));
        assert!(small.pixels().any(|pixel| (1..255).contains(&pixel[3])), "it has soft edges");
        for pixel in small.pixels().filter(|pixel| pixel[3] > 8) {
            assert!(pixel.0[..3].iter().all(|colour| *colour > 225), "{pixel:?}");
        }
        assert_eq!(shrunk(RgbaImage::new(32, 32), 40).width(), 32, "larger is up to the card");
    }

    #[test]
    fn a_file_tells_its_name_and_has_its_picture() {
        let windows = std::env::var("SystemRoot").unwrap();
        let explorer = Path::new(&windows).join("explorer.exe");
        let game = OfWindows.in_file(&explorer).unwrap();
        assert_eq!(
            (game.exe.as_str(), game.path.as_str()),
            ("explorer.exe", explorer.to_str().unwrap())
        );
        // It has one in every language.
        assert!(!same_program(&game.name, "explorer") && !game.name.is_empty(), "{}", game.name);
        for size in [24, 30, 40, 55, 88] {
            let picture = Library::open(&explorer).unwrap().icon(size).map(|it| shrunk(it, size));
            let picture = picture.unwrap();
            assert_eq!(picture.dimensions(), (size, size));
            let seen = picture.pixels().filter(|pixel| pixel[3] > 200).count();
            assert!(seen * 4 > picture.pixels().len(), "one can see something of it");
            assert_eq!(picture.get_pixel(0, 0)[3], 0, "it is no square");
        }
        assert!(OfWindows.picture(&explorer, 40).is_some());
    }

    #[test]
    fn a_file_without_any_of_that_is_no_trouble() {
        let own = std::env::current_exe().unwrap();
        let game = OfWindows.in_file(&own).unwrap();
        assert_eq!(game.name, own.file_stem().unwrap().to_str().unwrap());
        for gone in [&own, Path::new(r"Q:\nowhere\game.exe"), Path::new(""), Path::new(r"C:\")] {
            assert!(OfWindows.picture(gone, 40).is_none(), "{}", gone.display());
        }
        assert_eq!(OfWindows.in_file(Path::new(r"C:\")), None);
        let game = OfWindows.in_file(Path::new(r"Q:\nowhere\game.exe")).unwrap();
        assert_eq!((game.exe.as_str(), game.name.as_str()), ("game.exe", "game"));
    }

    /// Whatever is open on this computer. What that is stays between it and its user.
    #[test]
    fn each_program_is_there_once() {
        let running = OfWindows.running();
        for (at, game) in running.iter().enumerate() {
            assert!(!running[..at].iter().any(|other| other.is(&game.exe)), "twice");
            assert!(!game.name.is_empty() && !game.is("explorer.exe"));
            assert!(game.settings.is_empty() && Path::new(&game.path).is_file());
        }
    }
}
