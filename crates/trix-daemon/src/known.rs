//! The games Discord knows: which program is which game, what it is called and where its
//! logo is.
//!
//! The list comes with Trix, so nobody is asked anything while it runs. It is made from
//! Discord's own by `examples/make-games-list.rs`, and a game that comes out later is
//! unknown until the next release. One line for each program, sorted by its file:
//!
//! ```text
//! cs2.exe    win64    Counter-Strike 2    1158877933042143272/558f5a26ecb3b17c3dea3d15c1df537a
//! ```
//!
//! The file, the folders it has to lie in, which may be none, the name of the game and its
//! logo, with a tab between them. A line without a name is a game that the card keeps to
//! itself: whoever plays one for adults did not ask for their friends to hear of it.
//!
//! It is searched where it lies. In memory it would be a megabyte that the recorder keeps
//! for one short question each time another program comes to the front.

const LIST: &str = include_str!("../assets/games.txt");

/// Programs that run more than one game. How the title of the window begins says which, and
/// the last one is a program that only this game has.
const BY_TITLE: [(&str, &str, &str); 5] = [
    ("java.exe", "Minecraft", "minecraft.windows.exe"),
    ("javaw.exe", "Minecraft", "minecraft.windows.exe"),
    ("javaw.exe", "Lunar Client", "minecraft.windows.exe"),
    ("hl.exe", "Counter-Strike", "cstrike.exe"),
    ("hl.exe", "Condition Zero", "cstrike.exe"),
];

/// A game on the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Known {
    /// Empty if the card is to keep it to itself.
    pub(crate) name: &'static str,
    logo: &'static str,
}

impl Known {
    /// The address of its logo, if it has one. It is Discord that goes there, not Trix.
    pub(crate) fn logo(&self) -> Option<String> {
        let at = self.logo;
        (!at.is_empty()).then(|| format!("https://cdn.discordapp.com/app-icons/{at}.png?size=256"))
    }
}

/// Whether it takes the title of the window to know what this program runs.
pub(crate) fn takes_the_title(exe: &str) -> bool {
    BY_TITLE.iter().any(|(program, ..)| exe.eq_ignore_ascii_case(program))
}

/// The game whose program lies at `path`. `title` is what stands on its window, for the few
/// programs that [`takes_the_title`] is true of.
pub(crate) fn find(path: &str, title: &str) -> Option<Known> {
    find_in(LIST, path, title)
}

fn find_in(list: &'static str, path: &str, title: &str) -> Option<Known> {
    let path = path.to_lowercase().replace('\\', "/");
    let (folders, file) = path.rsplit_once('/').unwrap_or(("", &path));
    // Minecraft writes this on the window of a server.
    let titled = BY_TITLE.iter().find(|(program, begins, _)| {
        *program == file && title.starts_with(begins) && !title.starts_with("Minecraft server")
    });
    let file = titled.map_or_else(|| without_build(file), |(.., only)| (*only).to_string());
    lines_of(list, &file)
        .filter(|(within, _)| lies_in(folders, within))
        .max_by_key(|(within, _)| within.len())
        .map(|(_, game)| game)
}

/// FiveM and RedM call their program after the build of the game that runs in it:
/// `FiveM_b3258_GTAProcess.exe`.
fn without_build(file: &str) -> String {
    let build = file.split_once("_b").and_then(|(name, rest)| {
        let rest = rest.trim_start_matches(|letter: char| letter.is_ascii_digit());
        rest.starts_with("_gtaprocess").then(|| format!("{name}{rest}"))
    });
    build.unwrap_or_else(|| file.to_string())
}

/// Whether `folders` ends with `within`, and does not only look like it.
fn lies_in(folders: &str, within: &str) -> bool {
    let before = folders.strip_suffix(within);
    before.is_some_and(|before| within.is_empty() || before.is_empty() || before.ends_with('/'))
}

/// The lines for this file: the folders in them, and the game.
fn lines_of<'a>(
    list: &'static str,
    file: &'a str,
) -> impl Iterator<Item = (&'static str, Known)> + 'a {
    // Where the first of them is, if there is one. Both ends are always the start of a line
    // or the end of the list.
    let (mut low, mut high) = (0, list.len());
    while low < high {
        let middle = low + (high - low) / 2;
        let before = &list.as_bytes()[..middle];
        let start = before.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
        let line = list[start..].lines().next().unwrap_or_default();
        if line.split('\t').next().unwrap_or_default() < file {
            let end = list.as_bytes()[middle..].iter().position(|byte| *byte == b'\n');
            low = end.map_or(list.len(), |at| middle + at + 1);
        } else {
            high = start;
        }
    }
    // `lines` also takes a line end with two characters, which git may have made of one.
    list[low..].lines().map_while(move |line| {
        let mut parts = line.split('\t');
        let same = parts.next()? == file;
        let (within, name, logo) = (parts.next()?, parts.next()?, parts.next()?);
        same.then_some((within, Known { name, logo }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(path: &str) -> Option<&'static str> {
        find(path, "").map(|game| game.name)
    }

    #[test]
    fn a_program_is_known_by_its_file_and_its_folders() {
        let steam = r"D:\SteamLibrary\steamapps\common";
        let cs2 = format!(r"{steam}\Counter-Strike Global Offensive\game\bin\win64\cs2.exe");
        let cs2 = find(&cs2, "").expect("everybody knows it");
        assert_eq!(cs2.name, "Counter-Strike 2");
        let logo = cs2.logo().expect("and its logo");
        let place = "https://cdn.discordapp.com/app-icons/1158877933042143272/";
        assert!(logo.starts_with(place) && logo.ends_with(".png?size=256"), "{logo}");

        for (path, game) in [
            (
                r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe",
                "VALORANT",
            ),
            (r"C:\Riot Games\League of Legends\Game\League of Legends.exe", "League of Legends"),
            (
                r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe",
                "Fortnite",
            ),
            (
                r"C:\Program Files\WindowsApps\Microsoft.MinecraftUWP_1.21\Minecraft.Windows.exe",
                "Minecraft",
            ),
            (r"D:\Games\Metin2\metin2client.exe", "Metin2"),
            (r"D:\steamapps\common\Garrysmod\hl2.exe", "Garry's Mod"),
            (r"D:\steamapps\common\Team Fortress 2\tf_win64.exe", "Team Fortress 2"),
            (r"D:\steamapps\common\Half-Life 2\hl2.exe", "Half-Life 2"),
            (r"C:\x\FiveM.app\data\cache\subprocess\FiveM_b3258_GTAProcess.exe", "FiveM"),
        ] {
            assert_eq!(name(path), Some(game), "{path}");
        }
        // Many games have a `game.exe`, and nothing is one because of that alone.
        for path in
            [r"C:\Work\game.exe", r"C:\Program Files\Google\Chrome\chrome.exe", "", "cs2.exe"]
        {
            assert_eq!(name(path), None, "{path}");
        }
    }

    #[test]
    fn a_program_that_runs_many_games_is_told_by_its_window() {
        let java = r"C:\Users\x\runtime\bin\javaw.exe";
        let of = |path, title| find(path, title).map(|game| game.name);
        assert!(takes_the_title("JavaW.exe") && !takes_the_title("cs2.exe"));
        for title in ["Minecraft 1.21.4 - Singleplayer", "Minecraft* 1.20.1", "Lunar Client 1.8.9"]
        {
            assert_eq!(of(java, title), Some("Minecraft"), "{title}");
        }
        for title in ["", "Minecraft server", "Accounts of Minecraft"] {
            assert_eq!(of(java, title), None, "{title}");
        }
        assert_eq!(of(r"C:\cs\hl.exe", "Counter-Strike"), Some("Counter-Strike"));
        assert_eq!(of(r"C:\hl\hl.exe", "Half-Life"), Some("Half-Life"));
        assert_eq!(of(r"C:\x\cs2.exe", "Minecraft"), None, "nobody asked for the title");
    }

    #[test]
    fn the_folders_that_say_most_decide() {
        let list = "a.exe\t\tAnywhere\t\na.exe\tbin/x\tDeep\t1/a\na.exe\tx\tNear\t\nb.exe\ty\t\t\n";
        let of = |path| find_in(list, path, "").map(|game| game.name);
        assert_eq!(of(r"C:\bin\x\A.EXE"), Some("Deep"));
        assert_eq!(of(r"C:\other\x\a.exe"), Some("Near"));
        assert_eq!(of(r"C:\ax\a.exe"), Some("Anywhere"), "`ax` is not `x`");
        assert_eq!(of(r"x\a.exe"), Some("Near"));
        assert_eq!(of(r"C:\y\b.exe"), Some(""), "one that the card keeps to itself");
        assert_eq!(of(r"C:\b.exe"), None);
        assert_eq!(of(r"C:\c.exe"), None);
        assert_eq!(find_in("", r"C:\a.exe", ""), None);
    }

    /// Git makes two characters of a line end on some computers, and the one that builds the
    /// releases is one of them.
    #[test]
    fn the_end_of_a_line_is_no_part_of_the_logo() {
        let game = find_in("a.exe\t\tA\t1/a\r\nb.exe\t\tB\t2/b\r\n", r"C:\a.exe", "").unwrap();
        assert_eq!(game, Known { name: "A", logo: "1/a" });
    }

    /// The search relies on the order, and Discord on the rest.
    #[test]
    fn every_line_of_the_list_can_be_found_and_shown() {
        let mut before = ("", "");
        let mut count = 0;
        for line in LIST.lines() {
            let parts: Vec<_> = line.split('\t').collect();
            let [file, within, name, logo] = parts[..] else { panic!("{line:?}") };
            assert!(before < (file, within), "{line:?} is in the wrong place");
            before = (file, within);
            assert_eq!(file, file.to_lowercase());
            assert!(!file.contains('/') && !within.ends_with('/'), "{line:?}");
            assert!(name.encode_utf16().count() < 100, "{name:?} is too long");
            assert!(logo.is_empty() || !name.is_empty(), "{line:?}");
            let picture = logo.split_once('/').is_some_and(|(id, hash)| {
                id.bytes().all(|byte| byte.is_ascii_digit()) && hash.len() == 32
            });
            assert!(logo.is_empty() || picture, "{line:?}");
            count += 1;
            // All of it would take a debug build a while.
            if count % 50 == 0 {
                let found = find(&format!("c:/{within}/{file}"), "").map(|game| game.name);
                assert_eq!(found, Some(name), "{line:?}");
            }
        }
        assert!(count > 5_000, "{count} lines are not the whole list");
    }
}
