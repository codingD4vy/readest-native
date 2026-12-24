//! ponytail: Android shows what is read, and its keys, through a media session of its own, which is yet to come.

use crate::Readest;
use gpui::{Context, Window};

impl Readest {
    pub fn show_media(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}
