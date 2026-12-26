//! Help ▸ Pen and Touch Guide: what the pen and fingers do, a topic a page. The pictures aren't recordings: a small copy
//! of the workspace does each step itself, with a pen drawn over it, so they always show the app as it is.

mod card;
mod hand;
mod player;
mod stage;
#[cfg(test)]
mod tests;
mod topics;

pub(in crate::workspace) use card::covers;
pub(crate) use card::{Ask, Guide, home_card};
pub(in crate::workspace) use stage::{on_stage, saw_button};
