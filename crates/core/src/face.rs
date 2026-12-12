//! Which face the page shows, from what Fren is doing.

use ukoo_protocol::Face;

/// `awake` is None when Fren has no ears.
#[derive(Default)]
pub struct Doing {
    pub calling: bool,
    pub speaking: bool,
    /// The camera is on.
    pub looking: bool,
    /// Online, looking something up.
    pub looking_up: bool,
    pub replying: bool,
    pub awake: Option<bool>,
}

impl Doing {
    pub fn face(&self) -> Face {
        if self.calling {
            Face::Calling
        } else if self.speaking {
            Face::Speaking
        } else if self.looking {
            Face::Looking
        } else if self.looking_up {
            Face::LookingUp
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
        let everything = Doing { calling: true, speaking: true, looking: true, looking_up: true, replying: true, awake: Some(true) };
        assert_eq!(everything.face(), Face::Calling);
        assert_eq!(Doing { speaking: true, looking: true, replying: true, ..Doing::default() }.face(), Face::Speaking);
        assert_eq!(Doing { looking: true, looking_up: true, replying: true, ..Doing::default() }.face(), Face::Looking, "the camera first");
        assert_eq!(Doing { looking_up: true, replying: true, ..Doing::default() }.face(), Face::LookingUp);
        assert_eq!(Doing { replying: true, awake: Some(false), ..Doing::default() }.face(), Face::Thinking);
        assert_eq!(Doing { awake: Some(true), ..Doing::default() }.face(), Face::Listening);
        assert_eq!(Doing { awake: Some(false), ..Doing::default() }.face(), Face::Asleep);
        assert_eq!(Doing::default().face(), Face::Idle, "with no ears");
    }
}
