//! Plays clips (spec §7).
//!
//! Media Foundation decodes on the graphics card and shows the pictures in a
//! small window of its own, which lies over the place a page leaves free for
//! them. They pass neither through the processor nor through gpui. The price: a
//! page cannot draw anything over a video.

mod player;
#[cfg(test)]
pub mod sample;
mod silent;
mod surface;

use std::path::Path;
use std::rc::Rc;

use futures::channel::mpsc;
use gpui::{Bounds, Pixels, Window};

use player::Player;

/// A video as a page sees it. Once nobody holds it any more it stops, and
/// everything it used is given back.
///
/// Nothing here waits. What became of it is [`Said`].
pub trait Video {
    /// `scale` is how many pixels of the screen make a logical one.
    fn place(&self, spot: Spot, scale: f32);
    /// Until then it cannot be seen. Not before it is [`Said::Ready`], or it
    /// would be black at first.
    fn show(&self);
    /// At its end it starts over.
    fn play(&self);
    fn pause(&self);
    /// Goes to a moment, in milliseconds. Of several in a row only the last one
    /// counts. `number` comes back with what it says from there on.
    fn seek(&self, to: u64, number: u32);
    /// From 0 to 100.
    fn volume(&self, level: u8);
}

/// Where a video belongs, in the logical pixels of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub bounds: Bounds<Pixels>,
    /// Of its corners.
    pub radius: f32,
    /// How much of its lower end it leaves to the page. The picture stays as it
    /// is, as if something lay over it.
    pub covered: f32,
}

/// What a video is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Over and over, and without a sound.
    Preview,
    /// Once, this loud.
    Page { volume: u8 },
}

/// Either begins to play by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// What the file says about itself: its length in milliseconds, or 0 if it
    /// does not know, and the size of its pictures.
    Opened {
        length: u64,
        size: (u32, u32),
    },
    /// The first picture is there.
    Ready,
    /// Where it is while it plays. `seek` is the number of the last seek it has
    /// carried out.
    At {
        at: u64,
        seek: u32,
    },
    Ended {
        seek: u32,
    },
    /// It cannot be played. Why is for the log: these are Windows' words.
    Failed(String),
}

/// A video and what it says about itself. Once that ends, nobody holds the file
/// any more.
pub type Playing = (Rc<dyn Video>, mpsc::UnboundedReceiver<Said>);

/// Plays a file in a window. Tests have videos of their own, which show nothing.
pub type Videos = Rc<dyn Fn(&Path, How, &Window) -> Result<Playing, String>>;

pub fn of_windows() -> Videos {
    Rc::new(|file, how, window| {
        let parent = crate::handle_of(window).ok_or("the window has no handle")?;
        let (player, said) = Player::new(parent, file, how).map_err(|why| why.to_string())?;
        Ok((Rc::new(player), said))
    })
}
