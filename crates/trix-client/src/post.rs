//! Showing the post of a clip, in the Discord app if there is one.

use trix_proto::Shared;

use crate::shell;

/// Opens the message a clip was sent in. On a PC without the Discord app that is in the
/// browser.
pub fn open(post: &Shared) -> Result<(), String> {
    let place = place_of(post).ok_or("Trix does not know any more where this post is.")?;
    if shell::opens("discord") && shell::open(&format!("discord://-/channels/{place}")) {
        return Ok(());
    }
    match shell::open(&format!("https://discord.com/channels/{place}")) {
        true => Ok(()),
        false => Err("Windows could not open your browser.".to_string()),
    }
}

/// Server, channel and message. They were read from a file and are about to be handed to
/// Windows, so they have to be what Discord's are, and those are numbers.
fn place_of(post: &Shared) -> Option<String> {
    let ids = [&post.guild_id, &post.channel_id, &post.message_id];
    let number =
        |id: &&String| (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
    ids.iter().all(number).then(|| ids.map(String::as_str).join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(guild_id: &str, channel_id: &str, message_id: &str) -> Shared {
        Shared {
            webhook_id: "1".to_string(),
            guild_id: guild_id.to_string(),
            channel_id: channel_id.to_string(),
            message_id: message_id.to_string(),
            in_thread: false,
            sent: "2026-12-23T21:16:00+03:00".to_string(),
            bytes: 1,
        }
    }

    #[test]
    fn a_post_is_a_server_a_channel_and_a_message() {
        let place = place_of(&post("290926798626357999", "1", "12345678901234567890"));
        assert_eq!(place.as_deref(), Some("290926798626357999/1/12345678901234567890"));
    }

    /// Whoever can write into the clips folder must not be able to have something opened.
    #[test]
    fn nothing_but_numbers_gets_into_an_address() {
        for bad in ["", "1/../..", "1 2", "@me", "\"", "1?x=1", "١٢٣", "123456789012345678901"] {
            assert_eq!(place_of(&post(bad, "1", "1")), None, "{bad:?}");
            assert_eq!(place_of(&post("1", bad, "1")), None, "{bad:?}");
            assert_eq!(place_of(&post("1", "1", bad)), None, "{bad:?}");
            assert!(open(&post("1", "1", bad)).is_err());
        }
    }
}
