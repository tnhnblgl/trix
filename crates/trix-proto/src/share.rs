//! Sharing a clip: where it went, what is on its way, and how large it may be.

use std::fmt;

use serde::{Deserialize, Serialize};

const MIB: u64 = 1024 * 1024;

/// Where a clip was posted. Part of its metadata from then on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    /// The webhook that posted it. Discord gives the link of the video to no
    /// other, and lets no other delete the post.
    pub webhook_id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub message_id: String,
    /// Whether that channel is a thread, or a post in a forum. Discord wants to
    /// be told so with every question about the message.
    #[serde(default, skip_serializing_if = "is_false")]
    pub in_thread: bool,
    /// When, written like [`ClipMeta::created`](crate::ClipMeta::created).
    pub sent: String,
    /// How large the video was that was sent, which may be less than the clip.
    pub bytes: u64,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// Everything there is to show about sharing: the answer to `share.get`, and
/// the `share_changed` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShareState {
    /// How many changes there had been. An answer and an event travel on ways of
    /// their own, and the one that arrives last may be the older one.
    pub revision: u64,
    /// `false` if this recorder has no program to send with.
    pub available: bool,
    /// `None` until the user has given an address.
    pub channel: Option<Channel>,
    /// The boost level of the server: 0, 2 or 3. Level 1 allows no more than 0.
    pub boost_level: u8,
    /// The largest file that server takes.
    pub limit_bytes: u64,
    /// What waits, is on its way or has failed, in the order it was asked for.
    pub jobs: Vec<Job>,
}

/// All that is ever told about the channel. Its address is as good as a
/// password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    /// What the webhook is called. Its posts stand under this name.
    pub name: String,
}

/// One clip that is to be sent. There is at most one for each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub clip_id: String,
    pub shrink: bool,
    /// `None` sends all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Part>,
    #[serde(flatten)]
    pub stage: Stage,
    /// It failed while no client was there, and this is the first to hear of it.
    /// Only the answer to `share.get` says so.
    #[serde(default, skip_serializing_if = "is_false")]
    pub news: bool,
}

/// A part of a clip, in milliseconds from its beginning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub start_ms: u64,
    pub end_ms: u64,
}

/// How far a [`Job`] is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Stage {
    /// For the one before it.
    Waiting,
    Cutting,
    Shrinking {
        percent: u8,
    },
    Sending {
        sent: u64,
        total: u64,
    },
    /// It stays like this until it is cancelled or asked for again.
    Failed {
        /// For the user to read.
        why: String,
    },
}

/// Text that must not turn up in a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

/// The largest file a Discord server takes at this boost level.
pub const fn limit_bytes(boost_level: u8) -> u64 {
    match boost_level {
        3 => 100 * MIB,
        2 => 50 * MIB,
        _ => 20 * MIB,
    }
}

/// Whether a part of a clip fits, going by what it is estimated to have. That is off by a
/// few hundredths of a percent, so a little is kept free: what reads as the limit itself
/// is too much, and what reads as a tenth of a megabyte less is not.
pub const fn part_fits(bytes: u64, limit: u64) -> bool {
    bytes.saturating_add(MIB / 20) <= limit
}

/// What the sound of a clip takes each second, for a clip whose sound has not
/// been measured. Trix records it at 192 kbit/s.
pub const SOUND_BYTES_PER_SECOND: u64 = 24_000;

/// The picture of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Picture {
    fn pixels_per_second(self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * u64::from(self.fps)
    }

    /// The same picture with this many lines. Encoders only take even sizes.
    fn with_lines(self, lines: u32) -> Self {
        let (width, height) = (u64::from(self.width), u64::from(self.height.max(1)));
        let width = (width * u64::from(lines) + height / 2) / height;
        Self { width: width as u32 & !1, height: lines, ..self }
    }
}

/// What a clip becomes when it is made to fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Smaller {
    pub picture: Picture,
    /// For the picture alone.
    pub bits_per_second: u64,
}

/// How much of the limit the new file is made for. Encoders miss their aim.
const AIM_PERCENT: u64 = 96;

/// With fewer bits for each thousand pixels, a smaller picture looks better.
/// Measured with clips of fast games: `how_much_is_lost` in `trix-core`.
const BITS_PER_THOUSAND_PIXELS: u64 = 35;

/// With less than this nothing worth sending comes out, however small it is.
const LEAST_BITS_PER_SECOND: u64 = 1_000_000;

/// How to make a clip fit into `limit` bytes, or `None` if it is too long for
/// that. `sound` is what its sound takes, in bytes.
///
/// The window says it before the user decides, the program that sends does it.
pub fn smaller(limit: u64, length_ms: u64, picture: Picture, sound: u64) -> Option<Smaller> {
    let bytes = (limit / 100 * AIM_PERCENT).checked_sub(sound)?;
    let bits_per_second = (bytes * 8 * 1000).checked_div(length_ms)?;
    let picture = [1080, 720, 540]
        .into_iter()
        .filter(|lines| *lines < picture.height)
        .map(|lines| picture.with_lines(lines))
        .fold(picture, |chosen, next| {
            let enough = chosen.pixels_per_second() * BITS_PER_THOUSAND_PIXELS / 1000;
            if bits_per_second >= enough { chosen } else { next }
        });
    (bits_per_second >= LEAST_BITS_PER_SECOND).then_some(Smaller { picture, bits_per_second })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SCREEN: Picture = Picture { width: 1920, height: 1200, fps: 60 };

    /// What `smaller` makes of a clip of that many seconds on a server without
    /// a boost.
    fn made(seconds: u64, picture: Picture) -> Option<(u32, u32, u64)> {
        smaller(limit_bytes(0), seconds * 1000, picture, seconds * SOUND_BYTES_PER_SECOND)
            .map(|it| (it.picture.width, it.picture.height, it.bits_per_second / 100_000))
    }

    #[test]
    fn a_server_takes_what_its_level_allows() {
        let in_mib = |level| limit_bytes(level) / MIB;
        assert_eq!([0, 1, 2, 3].map(in_mib), [20, 20, 50, 100]);
        // From a file somebody has written by hand.
        assert_eq!(in_mib(9), 20);
    }

    #[test]
    fn a_usual_clip_keeps_its_size() {
        assert_eq!(made(21, SCREEN), Some((1920, 1200, 74)));
        // Where the bits run short.
        assert_eq!(made(32, SCREEN), Some((1920, 1200, 48)));
        assert_eq!(made(33, SCREEN), Some((1728, 1080, 46)));
    }

    #[test]
    fn a_longer_one_becomes_smaller_until_it_is_too_long() {
        assert_eq!(made(60, SCREEN), Some((1152, 720, 24)));
        assert_eq!(made(120, SCREEN), Some((864, 540, 11)));
        assert_eq!(made(135, SCREEN), Some((864, 540, 10)));
        assert_eq!(made(136, SCREEN), None);
        // A boosted server takes it as it is.
        let sound = 60 * SOUND_BYTES_PER_SECOND;
        let boosted = smaller(limit_bytes(3), 60_000, SCREEN, sound);
        assert_eq!(boosted.map(|it| it.picture), Some(SCREEN));
    }

    #[test]
    fn half_the_frames_need_half_the_bits() {
        let calm = Picture { fps: 30, ..SCREEN };
        assert_eq!(made(61, calm), Some((1920, 1200, 24)));
        assert_eq!(made(70, calm), Some((1728, 1080, 21)));
    }

    /// Neither larger than it was, nor with an odd number of columns.
    #[test]
    fn sizes_encoders_take() {
        let small = Picture { width: 1280, height: 720, fps: 60 };
        assert_eq!(made(30, small), Some((1280, 720, 51)));
        assert_eq!(made(90, small), Some((960, 540, 15)));
        let tiny = Picture { width: 800, height: 500, fps: 60 };
        assert_eq!(made(120, tiny), Some((800, 500, 11)));
        let wide = Picture { width: 3440, height: 1440, fps: 60 };
        assert_eq!(made(30, wide), Some((1720, 720, 51)));
        let odd = Picture { width: 1366, height: 768, fps: 60 };
        assert_eq!(made(75, odd), Some((1280, 720, 19)));
    }

    #[test]
    fn a_clip_nothing_is_known_of_is_not_worked_out() {
        assert_eq!(smaller(limit_bytes(0), 0, SCREEN, 0), None);
        assert_eq!(smaller(limit_bytes(0), 1000, SCREEN, limit_bytes(0)), None);
        // It has no height. That is not divided by.
        let none = Picture { width: 0, height: 0, fps: 0 };
        assert!(smaller(limit_bytes(0), 1000, none, 0).is_some());
    }

    #[test]
    fn a_part_has_to_fit_with_something_to_spare() {
        let mib = |bytes: u64| format!("{:.1}", bytes as f64 / MIB as f64);
        for (level, fits, too_much) in
            [(0, "19.9", "20.0"), (2, "49.9", "50.0"), (3, "99.9", "100.0")]
        {
            let limit = limit_bytes(level);
            let largest = (0..limit).rfind(|bytes| part_fits(*bytes, limit)).unwrap();
            assert_eq!(
                (mib(largest - 1), mib(largest + 1)),
                (fits.to_string(), too_much.to_string())
            );
        }
        assert!(!part_fits(u64::MAX, limit_bytes(3)));
    }

    /// Published names.
    #[test]
    fn what_a_client_reads() {
        let job = |stage| Job {
            clip_id: "20261222_211405".to_string(),
            shrink: false,
            part: None,
            stage,
            news: false,
        };
        let state = ShareState {
            revision: 7,
            available: true,
            channel: Some(Channel { name: "Trix clips".to_string() }),
            boost_level: 2,
            limit_bytes: 52_428_800,
            jobs: vec![
                job(Stage::Sending { sent: 12, total: 19 }),
                Job {
                    shrink: true,
                    part: Some(Part { start_ms: 9400, end_ms: 20900 }),
                    ..job(Stage::Shrinking { percent: 42 })
                },
                job(Stage::Cutting),
                job(Stage::Waiting),
                Job { news: true, ..job(Stage::Failed { why: "No.".to_string() }) },
            ],
        };
        let id = "20261222_211405";
        let wire = json!({
            "revision": 7,
            "available": true,
            "channel": {"name": "Trix clips"},
            "boost_level": 2,
            "limit_bytes": 52_428_800,
            "jobs": [
                {"clip_id": id, "shrink": false, "stage": "sending", "sent": 12, "total": 19},
                {
                    "clip_id": id,
                    "shrink": true,
                    "part": {"start_ms": 9400, "end_ms": 20900},
                    "stage": "shrinking",
                    "percent": 42,
                },
                {"clip_id": id, "shrink": false, "stage": "cutting"},
                {"clip_id": id, "shrink": false, "stage": "waiting"},
                {"clip_id": id, "shrink": false, "stage": "failed", "why": "No.", "news": true},
            ],
        });
        assert_eq!(serde_json::to_value(&state).unwrap(), wire);
        assert_eq!(serde_json::from_value::<ShareState>(wire).unwrap(), state);
    }

    #[test]
    fn a_secret_is_not_written_down() {
        let secret = Secret("https://discord.com/api/webhooks/1/abc".to_string());
        assert_eq!(format!("{secret:?}"), "Secret");
        assert_eq!(format!("{:?}", Some(secret)), "Some(Secret)");
    }
}
