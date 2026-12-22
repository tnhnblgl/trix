//! The clocks here, as Windows is set.

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SSHORTTIME};
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use windows::core::PCWSTR;

use crate::model::time::{Hours, Now};

/// What a clock on the wall shows, and how people here read it. The tests have
/// one that stands still.
pub type Clock = Rc<dyn Fn() -> (Now, Hours)>;

pub fn of_windows() -> Clock {
    Rc::new(|| (now(), hours()))
}

fn now() -> Now {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut zone = TIME_ZONE_INFORMATION::default();
    // Minutes to add to the time here to get UTC.
    let behind = match unsafe { GetTimeZoneInformation(&mut zone) } {
        1 => zone.Bias + zone.StandardBias,
        2 => zone.Bias + zone.DaylightBias,
        // Summer time is unknown there.
        _ => zone.Bias,
    };
    Now { utc: since.as_secs() as i64, offset: i64::from(-behind) * 60 }
}

/// Whether the clock in the taskbar says 13:48 or 1:48 PM.
fn hours() -> Hours {
    let mut format = [0u16; 80];
    // No name means: as this user has set it.
    unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SSHORTTIME, Some(&mut format)) };
    if format.contains(&u16::from(b'h')) { Hours::Twelve } else { Hours::TwentyFour }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_tells_the_time() {
        let (now, _) = of_windows()();
        assert!(now.utc > 1_700_000_000, "{now:?}");
        // From Baker Island to the Line Islands.
        assert!((-12 * 3600..=14 * 3600).contains(&now.offset), "{now:?}");
        assert_eq!(now.offset % 900, 0);
    }
}
