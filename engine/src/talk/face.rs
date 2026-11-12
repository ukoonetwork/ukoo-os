//! Which face the page shows, from what Pebble is doing.

use crate::protocol::Face;

/// `awake` is None when Pebble has no ears.
#[derive(Default)]
pub(super) struct Doing {
    pub(super) calling: bool,
    pub(super) speaking: bool,
    pub(super) looking: bool,
    pub(super) replying: bool,
    pub(super) awake: Option<bool>,
}

impl Doing {
    pub(super) fn face(&self) -> Face {
        if self.calling {
            Face::Calling
        } else if self.speaking {
            Face::Speaking
        } else if self.looking {
            Face::Looking
        } else if self.replying {
            Face::Thinking
        } else {
            match self.awake {
                Some(true) => Face::Listening,
                Some(false) => Face::Asleep,
                None => Face::Idle,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_face_that_matters_most() {
        assert_eq!(Doing { calling: true, speaking: true, looking: true, replying: true, awake: Some(true) }.face(), Face::Calling);
        assert_eq!(Doing { speaking: true, looking: true, replying: true, ..Doing::default() }.face(), Face::Speaking);
        assert_eq!(Doing { looking: true, replying: true, ..Doing::default() }.face(), Face::Looking);
        assert_eq!(Doing { replying: true, awake: Some(false), ..Doing::default() }.face(), Face::Thinking);
        assert_eq!(Doing { awake: Some(true), ..Doing::default() }.face(), Face::Listening);
        assert_eq!(Doing { awake: Some(false), ..Doing::default() }.face(), Face::Asleep);
        assert_eq!(Doing::default().face(), Face::Idle, "with no ears");
    }
}
