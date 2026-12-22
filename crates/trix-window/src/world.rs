//! What the window needs from outside.

use std::sync::Arc;

use crate::clock::Clock;
use crate::dialogs::Dialogs;
use crate::keyboard::Keyboard;
use crate::link::Link;
use crate::memory::Memory;
use crate::programs::Programs;
use crate::updater::Updater;
use crate::video::Videos;

/// The tests put one together that exists in memory only.
#[derive(Clone)]
pub struct World {
    pub link: Arc<dyn Link>,
    pub clock: Clock,
    pub videos: Videos,
    pub memory: Memory,
    pub dialogs: Dialogs,
    pub keyboard: Keyboard,
    pub updater: Arc<dyn Updater>,
    pub programs: Arc<dyn Programs>,
}
