//! The simulator's rover, reached through rosbridge: JSON messages over a WebSocket.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message as Frame;

use crate::skills::{DriveDirection, Skill, TurnDirection};

pub const ROSBRIDGE: &str = "ws://localhost:9090";
// The TurtleBot's top speed is 0.26 m/s.
const SPEED: f64 = 0.2;
// action_msgs/GoalStatus.
const SUCCEEDED: i64 = 4;
const CANCELED: i64 = 5;
const ABORTED: i64 = 6;

/// What the rover says it is when the engine connects: the skills it has and the places it can drive to.
pub struct Description {
    pub skills: Vec<String>,
    pub places: Vec<Place>,
}

#[derive(Clone)]
pub struct Place {
    pub name: String,
    x: f64,
    y: f64,
    yaw: f64,
}

impl Description {
    pub fn skill_names(&self) -> Vec<&str> {
        self.skills.iter().map(String::as_str).collect()
    }

    pub fn place_names(&self) -> Vec<&str> {
        self.places.iter().map(|p| p.name.as_str()).collect()
    }
}

pub struct Rover {
    link: Arc<Link>,
    /// The skills from the last reply still being carried out.
    plan: Mutex<Option<JoinHandle<()>>>,
}

struct Link {
    out: mpsc::UnboundedSender<String>,
    answers: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    ids: AtomicU64,
    reports: mpsc::UnboundedSender<String>,
    places: OnceLock<Vec<Place>>,
    /// The goal under way, so a stop can cancel it.
    moving: Mutex<Option<(String, &'static str)>>,
}

impl Rover {
    /// Connects to rosbridge and asks the body what it is. Reports on the skills it carries out come out of the
    /// receiver, for the chat to show.
    pub async fn connect(url: &str) -> Result<(Rover, Description, mpsc::UnboundedReceiver<String>)> {
        let (socket, _) = tokio::time::timeout(Duration::from_secs(1), tokio_tungstenite::connect_async(url))
            .await
            .with_context(|| format!("no answer from {url}"))?
            .with_context(|| format!("nothing at {url}"))?;
        let (mut sink, mut stream) = socket.split();
        let (out, mut outgoing) = mpsc::unbounded_channel::<String>();
        let (reports, received) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            out,
            answers: Mutex::new(HashMap::new()),
            ids: AtomicU64::new(1),
            reports,
            places: OnceLock::new(),
            moving: Mutex::new(None),
        });

        tokio::spawn(async move {
            while let Some(text) = outgoing.recv().await {
                if sink.send(Frame::Text(text.into())).await.is_err() {
                    break;
                }
            }
        });
        let reader = link.clone();
        tokio::spawn(async move {
            while let Some(Ok(frame)) = stream.next().await {
                let Frame::Text(text) = frame else { continue };
                let Ok(message) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                if let Some(id) = message["id"].as_str()
                    && let Some(answer) = reader.answers.lock().unwrap().remove(id)
                {
                    answer.send(message).ok();
                }
            }
            reader.answers.lock().unwrap().clear();
            reader.report("Lost the rover: rosbridge closed the connection.".into());
        });

        let (id, answer) = link.expect();
        link.send(json!({ "op": "call_service", "id": id, "service": "/ukoo/body", "type": "std_srvs/srv/Trigger" }));
        let answer = tokio::time::timeout(Duration::from_secs(2), answer).await.context("the body didn't answer")??;
        let description = describe(answer["values"]["message"].as_str().context("the body didn't say what it is")?)?;
        link.places.set(description.places.clone()).ok();
        Ok((Rover { link, plan: Mutex::new(None) }, description, received))
    }

    /// Carries out the skills from one reply in order, after stopping whatever the last reply started.
    pub fn run(&self, skills: Vec<Skill>) {
        if let Some(plan) = self.plan.lock().unwrap().take() {
            plan.abort();
        }
        self.link.halt();
        let link = self.link.clone();
        let plan = tokio::spawn(async move {
            for skill in skills {
                let (start, name) = (Instant::now(), skill.to_string());
                match link.carry_out(&skill).await {
                    Ok(()) => link.report(format!("Done: {name} ({:.1} s)", start.elapsed().as_secs_f64())),
                    Err(e) => {
                        link.report(format!("Didn't finish {name}: {e:#}"));
                        break;
                    }
                }
            }
        });
        *self.plan.lock().unwrap() = Some(plan);
    }
}

impl Link {
    /// A fresh id, and where rosbridge's answer to it will arrive.
    fn expect(&self) -> (String, oneshot::Receiver<Value>) {
        let id = format!("ukoo-{}", self.ids.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = oneshot::channel();
        self.answers.lock().unwrap().insert(id.clone(), tx);
        (id, rx)
    }

    fn send(&self, message: Value) {
        self.out.send(message.to_string()).ok();
    }

    fn report(&self, text: String) {
        self.reports.send(text).ok();
    }

    async fn carry_out(&self, skill: &Skill) -> Result<()> {
        match skill {
            Skill::DriveTo { target } => {
                let place = self
                    .places
                    .get()
                    .into_iter()
                    .flatten()
                    .find(|p| p.name == *target)
                    .with_context(|| format!("{target} isn't a place this rover knows"))?;
                let (z, w) = ((place.yaw / 2.0).sin(), (place.yaw / 2.0).cos());
                let pose = json!({
                    "header": { "frame_id": "map" },
                    "pose": { "position": { "x": place.x, "y": place.y }, "orientation": { "z": z, "w": w } },
                });
                self.act("/navigate_to_pose", "nav2_msgs/action/NavigateToPose", json!({ "pose": pose })).await
            }
            Skill::Drive { direction, meters } => {
                let (action, action_type) = match direction {
                    DriveDirection::Forward => ("/drive_on_heading", "nav2_msgs/action/DriveOnHeading"),
                    DriveDirection::Back => ("/backup", "nav2_msgs/action/BackUp"),
                };
                let allowance = (meters / SPEED).ceil() as i64 + 10;
                let args = json!({ "target": { "x": meters }, "speed": SPEED, "time_allowance": { "sec": allowance } });
                self.act(action, action_type, args).await
            }
            Skill::Turn { direction, degrees } => {
                let sign = if *direction == TurnDirection::Left { 1.0 } else { -1.0 };
                let args = json!({ "target_yaw": sign * (*degrees as f64).to_radians(), "time_allowance": { "sec": 30 } });
                self.act("/spin", "nav2_msgs/action/Spin", args).await
            }
            Skill::Stop {} => {
                self.halt();
                Ok(())
            }
            other => bail!("this rover can't {other}"),
        }
    }

    /// Sends an action goal and waits for how it ended.
    async fn act(&self, action: &'static str, action_type: &str, args: Value) -> Result<()> {
        let (id, answer) = self.expect();
        *self.moving.lock().unwrap() = Some((id.clone(), action));
        self.send(json!({ "op": "send_action_goal", "id": id, "action": action, "action_type": action_type, "args": args }));
        let answer = answer.await;
        {
            let mut moving = self.moving.lock().unwrap();
            if moving.as_ref().is_some_and(|(under_way, _)| *under_way == id) {
                *moving = None;
            }
        }
        let answer = answer.context("lost the rover")?;
        match answer["status"].as_i64() {
            Some(SUCCEEDED) => Ok(()),
            Some(CANCELED) => bail!("stopped"),
            Some(ABORTED) => bail!("Nav2 gave up"),
            _ => bail!("{}", answer["values"].as_str().unwrap_or("rosbridge refused the goal")),
        }
    }

    /// Cancels the goal under way, if any; Nav2 stops the wheels when it cancels.
    fn halt(&self) {
        if let Some((id, action)) = self.moving.lock().unwrap().take() {
            self.send(json!({ "op": "cancel_action_goal", "id": id, "action": action }));
        }
    }
}

fn describe(text: &str) -> Result<Description> {
    let body: Value = serde_json::from_str(text).context("the body's description isn't JSON")?;
    if body["kind"] != "rover" {
        bail!("the body is a {}, not a rover", body["kind"]);
    }
    let skills = body["skills"].as_array().context("the body listed no skills")?;
    let places = body["places"].as_object().context("the body listed no places")?;
    Ok(Description {
        skills: skills.iter().filter_map(|s| s.as_str().map(String::from)).collect(),
        places: places
            .iter()
            .map(|(name, at)| Place {
                name: name.clone(),
                x: at["x"].as_f64().unwrap_or(0.0),
                y: at["y"].as_f64().unwrap_or(0.0),
                yaw: at["yaw"].as_f64().unwrap_or(0.0),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_body_says_it_is() {
        let text = r#"{"kind": "rover", "skills": ["drive_to", "stop"], "places": {"red_tent": {"x": 4.3, "y": 3.0, "yaw": 0.0}, "blue_tent": {"x": -4.0, "y": 3.3, "yaw": 1.57}}}"#;
        let body = describe(text).unwrap();
        assert_eq!(body.skill_names(), ["drive_to", "stop"]);
        assert_eq!(body.place_names(), ["red_tent", "blue_tent"]);
        assert!(describe(r#"{"kind": "drone", "skills": [], "places": {}}"#).is_err());
    }
}
