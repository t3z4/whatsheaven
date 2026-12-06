//! Server-reported chat and message state adoption: the
//! apply_*_changed family and its shared write-through, chat
//! deletion and clearing adoption, and the matching restores.

use super::*;

mod chat_state;
mod deletion;

#[cfg(test)]
mod mention_badge_tests;
#[cfg(test)]
mod star_pin_tests;
