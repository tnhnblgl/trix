//! What stands for a program wherever it is named: the picture its file has, or the
//! first letter of its name.

use std::sync::Arc;

use gpui::{Div, ObjectFit, RenderImage, SharedString, div, img, prelude::*, px};

use super::theme::*;
use crate::model::games::letter;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    letter: SharedString,
    picture: Option<Arc<RenderImage>>,
}

impl Face {
    pub fn new(name: &str, picture: Option<Arc<RenderImage>>) -> Self {
        Self { letter: letter(name).into(), picture }
    }

    pub fn drawn(&self, size: f32) -> Div {
        let face = div().flex_none().size(px(size));
        match &self.picture {
            Some(picture) => {
                face.child(img(Arc::clone(picture)).size_full().object_fit(ObjectFit::Contain))
            }
            None => face
                .rounded(px(size / 4.0))
                .bg(RAISED)
                .border_1()
                .border_color(EDGE)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(size * 0.42))
                .text_color(DIM)
                .font_weight(HEAVY)
                .child(self.letter.clone()),
        }
    }
}
