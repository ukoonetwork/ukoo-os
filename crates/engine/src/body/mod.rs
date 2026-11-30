//! What Fren does in the world: the rover link with the Guardian in front of it (with the `robot` feature), the camera,
//! and the face page with what it shows.

pub mod eyes;
pub mod guardian;
#[cfg(feature = "robot")]
pub mod moves;
pub mod page;
#[cfg(feature = "robot")]
pub mod rover;
#[cfg(not(feature = "robot"))]
#[path = "rover_none.rs"]
pub mod rover;
pub mod show;
pub mod web;
