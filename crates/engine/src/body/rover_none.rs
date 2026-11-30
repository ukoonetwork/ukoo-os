//! No body: `body::rover` as built without the `robot` feature. Fren never looks for one, so none of these is ever made.

use std::time::Instant;

use anyhow::Result;
use tokio::sync::mpsc;
use ukoo_core::contract::Body;
use ukoo_core::skills::Skill;
use ukoo_protocol::{Card, Pose};

const NEVER: &str = "built without the robot feature, Fren has no body";

pub struct Rover;

#[derive(Clone)]
pub struct Brake;

pub struct Tracker;

/// Never a body.
pub async fn find() -> Result<Option<(Rover, Body, String, mpsc::UnboundedReceiver<String>)>> {
    Ok(None)
}

impl Rover {
    pub fn run(&self, _: Vec<Skill>, _: Instant) {
        unreachable!("{NEVER}")
    }

    pub fn check(&self, _: &[Skill]) -> Result<(), String> {
        unreachable!("{NEVER}")
    }

    pub fn brake(&self) -> Brake {
        unreachable!("{NEVER}")
    }

    pub fn tracker(&self) -> Tracker {
        unreachable!("{NEVER}")
    }

    pub fn camp(&self) -> Card {
        unreachable!("{NEVER}")
    }
}

impl Tracker {
    pub fn now(&self) -> Option<Pose> {
        unreachable!("{NEVER}")
    }
}

impl Brake {
    pub fn stop(&self, _: Instant) -> bool {
        unreachable!("{NEVER}")
    }

    pub fn moving(&self) -> bool {
        unreachable!("{NEVER}")
    }
}
