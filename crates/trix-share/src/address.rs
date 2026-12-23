//! The address of a webhook, which is all it takes to post to its channel.

use trix_proto::share::Secret;

/// What Trix needs of an address. It always speaks to Discord itself, whatever
/// host was pasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub id: String,
    token: Secret,
    /// A thread of the webhook's channel to post in.
    pub thread_id: Option<String>,
}

impl Address {
    /// Reads what Discord's "Copy Webhook URL" gives, in all the forms it has
    /// had, and with what gets caught up in copying.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_matches(['<', '>', '"', '\'']);
        let rest = text.split_once("://").map_or(text, |(_, rest)| rest);
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (path, query) = (path.split('#').next()?, query.split('#').next()?);

        let mut parts = path.split('/').filter(|part| !part.is_empty());
        let host = parts.next()?.to_ascii_lowercase();
        let of_discord = ["discord.com", "discordapp.com"].iter().any(|known| {
            host == *known || host.strip_suffix(known).is_some_and(|sub| sub.ends_with('.'))
        });
        if !of_discord || parts.next()? != "api" {
            return None;
        }
        let mut next = parts.next()?;
        if next.strip_prefix('v').is_some_and(is_number) {
            next = parts.next()?;
        }
        if next != "webhooks" {
            return None;
        }
        // More may follow: `/slack` and `/github` are other ways to post there.
        let (id, token) = (parts.next()?, parts.next()?);
        let thread_id = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("thread_id="))
            .filter(|id| is_number(id))
            .map(str::to_owned);
        (is_number(id) && is_token(token)).then(|| Self {
            id: id.to_owned(),
            token: Secret(token.to_owned()),
            thread_id,
        })
    }

    /// Nothing but what is needed, in a form [`parse`](Self::parse) reads.
    pub fn to_text(&self) -> String {
        let thread = self.thread_id.as_ref().map(|id| format!("?thread_id={id}"));
        let (id, token) = (&self.id, &self.token.0);
        format!("https://discord.com/api/webhooks/{id}/{token}{}", thread.unwrap_or_default())
    }

    /// The same webhook, for something in this thread or in none.
    pub(crate) fn in_thread(&self, thread_id: Option<String>) -> Self {
        Self { thread_id, ..self.clone() }
    }

    /// The part of a request's path that stands for this webhook.
    pub(crate) fn path(&self) -> String {
        format!("webhooks/{}/{}", self.id, self.token.0)
    }
}

/// Discord's ids have up to twenty digits. They go into requests, and into the
/// link that opens a post.
pub(crate) fn is_number(text: &str) -> bool {
    (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_token(text: &str) -> bool {
    (1..=200).contains(&text.len())
        && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "1184561234567890123";
    const TOKEN: &str = "aB3-_dEfGhIjKlMnOpQrStUvWxYz0123456789aB3-_dEfGhIjKlMnOpQrStUvWxYz01";

    fn read(text: &str) -> Option<(String, String, Option<String>)> {
        Address::parse(text).map(|it| (it.id, it.token.0, it.thread_id))
    }

    #[test]
    fn every_form_discord_has_handed_out() {
        let whole = Some((ID.to_string(), TOKEN.to_string(), None));
        for text in [
            format!("https://discord.com/api/webhooks/{ID}/{TOKEN}"),
            format!("https://discordapp.com/api/webhooks/{ID}/{TOKEN}"),
            format!("https://ptb.discord.com/api/webhooks/{ID}/{TOKEN}"),
            format!("https://canary.discord.com/api/webhooks/{ID}/{TOKEN}"),
            format!("https://discord.com/api/v10/webhooks/{ID}/{TOKEN}"),
            format!("https://discord.com/api/webhooks/{ID}/{TOKEN}/"),
            format!("https://discord.com/api/webhooks/{ID}/{TOKEN}/slack"),
            format!("https://discord.com/api/webhooks/{ID}/{TOKEN}?wait=true"),
            format!("  https://discord.com/api/webhooks/{ID}/{TOKEN}\r\n"),
            format!("<https://Discord.com/api/webhooks/{ID}/{TOKEN}>"),
            format!("discord.com/api/webhooks/{ID}/{TOKEN}"),
        ] {
            assert_eq!(read(&text), whole, "{text}");
        }
    }

    #[test]
    fn a_thread_is_kept() {
        let text = format!("https://discord.com/api/webhooks/{ID}/{TOKEN}?wait=true&thread_id=77");
        let address = Address::parse(&text).unwrap();
        assert_eq!(address.thread_id.as_deref(), Some("77"));
        assert_eq!(Address::parse(&address.to_text()), Some(address));
    }

    #[test]
    fn what_is_written_down_is_read_again() {
        let address = Address::parse(&format!("discordapp.com/api/webhooks/{ID}/{TOKEN}")).unwrap();
        assert_eq!(address.to_text(), format!("https://discord.com/api/webhooks/{ID}/{TOKEN}"));
        assert_eq!(Address::parse(&address.to_text()), Some(address));
    }

    /// Nothing of these may end up in a request.
    #[test]
    fn what_is_no_address_of_a_webhook() {
        for text in [
            "",
            "hello",
            "https://discord.com",
            "https://discord.com/channels/1/2/3",
            "https://discord.gg/abcdef",
            &format!("https://discord.com/api/webhooks/{ID}"),
            &format!("https://discord.com/api/webhooks/{ID}/"),
            &format!("https://discord.com/api/webhooks/x{ID}/{TOKEN}"),
            &format!("https://discord.com/api/webhooks/{ID}/to ken"),
            &format!("https://discord.com/api/webhooks/{ID}/to%2Fken"),
            &format!("https://discord.com.evil.example/api/webhooks/{ID}/{TOKEN}"),
            &format!("https://evildiscord.com/api/webhooks/{ID}/{TOKEN}"),
            &format!("https://discord.com@evil.example/api/webhooks/{ID}/{TOKEN}"),
            &format!("https://hooks.example/api/webhooks/{ID}/{TOKEN}"),
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn it_does_not_show_in_a_log() {
        let text = format!("https://discord.com/api/webhooks/{ID}/{TOKEN}");
        assert!(!format!("{:?}", Address::parse(&text)).contains(TOKEN));
    }
}
