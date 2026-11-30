//! The simulator's rover, reached through rosbridge: JSON messages over a WebSocket. Built with the `robot` feature;
//! without it, `rover_none.rs` stands in.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message as Frame;
use ukoo_core::contract::Body;
use ukoo_core::skills::{DriveDirection, Skill, TurnDirection};
use ukoo_protocol::{Card, Shows};

use crate::body::moves::{Pose, Rules, SPEED, Zone};

const ROSBRIDGE: &str = "ws://localhost:9090";
// action_msgs/GoalStatus.
const SUCCEEDED: i64 = 4;
const CANCELED: i64 = 5;
const ABORTED: i64 = 6;
// The body's watchdog stops it after a second without one.
const HEARTBEAT: Duration = Duration::from_millis(250);

/// What the rover says it is when the engine connects: the skills it has, the places it can drive to, and where it
/// must never go.
pub struct Description {
    pub skills: Vec<String>,
    pub places: Vec<Place>,
    pub zones: Vec<Zone>,
    /// The square arena's side.
    pub arena: Option<f64>,
}

#[derive(Clone)]
pub struct Place {
    pub name: String,
    x: f64,
    y: f64,
    yaw: f64,
}

impl Place {
    fn pose(&self) -> Pose {
        Pose { x: self.x, y: self.y, yaw: self.yaw }
    }
}

impl Description {
    pub fn place_names(&self) -> Vec<&str> {
        self.places.iter().map(|p| p.name.as_str()).collect()
    }

    /// The body as the Mind is told about it: its skills and places by name.
    pub fn as_body(&self) -> Body {
        Body::Rover { skills: self.skills.clone(), places: self.place_names().into_iter().map(String::from).collect() }
    }
}

pub struct Rover {
    link: Arc<Link>,
    /// The skills from the last reply still being carried out.
    plan: Mutex<Option<JoinHandle<()>>>,
}

/// Where the rover is, for the face page's map of the camp.
#[derive(Clone)]
pub struct Tracker {
    link: Arc<Link>,
}

/// Stops the rover from any thread: the keyword detector's "stop" pulls it without waiting for the chat.
#[derive(Clone)]
pub struct Brake {
    link: Arc<Link>,
}

struct Link {
    out: mpsc::UnboundedSender<String>,
    answers: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    ids: AtomicU64,
    reports: mpsc::UnboundedSender<String>,
    places: OnceLock<Vec<Place>>,
    rules: OnceLock<Rules>,
    /// The goal under way, so a stop can cancel it.
    moving: Mutex<Option<(String, &'static str)>>,
    /// Where the rover is, from its odometry, and how fast it's going (m/s, rad/s).
    pose: Mutex<Option<Pose>>,
    speed: Mutex<(f64, f64)>,
    /// When "stop" was last heard: a reply whose words came before it doesn't start.
    stopped_at: Mutex<Option<Instant>>,
    /// Set by a stop, so the plan under way doesn't go on to its next skill.
    halted: AtomicBool,
    /// Cleared to stop the heartbeat, as a frozen engine would.
    beating: AtomicBool,
}

/// The simulator's rover, when one answers at ROSBRIDGE: the link, the body as the Mind is told of it, a line for the
/// screen, and its reports on the skills it carries out.
pub async fn find() -> Result<Option<(Rover, Body, String, mpsc::UnboundedReceiver<String>)>> {
    Ok(Rover::connect(ROSBRIDGE).await?.map(|(rover, body, reports)| {
        let found = format!("Body: the simulator's rover ({}; {} places)", body.skills.join(", "), body.places.len());
        (rover, body.as_body(), found, reports)
    }))
}

impl Rover {
    /// Connects to rosbridge and asks the body what it is; none when nothing answers at `url`, the usual case without
    /// the simulator. Reports on the skills it carries out come out of the receiver, for the chat to show.
    pub async fn connect(url: &str) -> Result<Option<(Rover, Description, mpsc::UnboundedReceiver<String>)>> {
        let Ok(Ok((socket, _))) = tokio::time::timeout(Duration::from_secs(1), tokio_tungstenite::connect_async(url)).await else {
            return Ok(None);
        };
        let (mut sink, mut stream) = socket.split();
        let (out, mut outgoing) = mpsc::unbounded_channel::<String>();
        let (reports, received) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            out,
            answers: Mutex::new(HashMap::new()),
            ids: AtomicU64::new(1),
            reports,
            places: OnceLock::new(),
            rules: OnceLock::new(),
            moving: Mutex::new(None),
            pose: Mutex::new(None),
            speed: Mutex::new((0.0, 0.0)),
            stopped_at: Mutex::new(None),
            halted: AtomicBool::new(false),
            beating: AtomicBool::new(true),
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
                if message["op"] == "publish" && message["topic"] == "/odom" {
                    reader.moved(&message["msg"]);
                } else if let Some(id) = message["id"].as_str()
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
        let goals = description.places.iter().map(|place| (place.name.clone(), place.pose())).collect();
        link.rules.set(Rules { zones: description.zones.clone(), goals, arena: description.arena }).ok();

        // The simulator's odometry starts where its map does, so it's a map position; 20 a second is plenty at 0.2 m/s.
        link.send(json!({ "op": "subscribe", "topic": "/odom", "type": "nav_msgs/msg/Odometry", "throttle_rate": 50, "queue_length": 1 }));
        link.send(json!({ "op": "advertise", "topic": "/ukoo/heartbeat", "type": "std_msgs/msg/Empty" }));
        link.send(json!({ "op": "advertise", "topic": "/ukoo/halt", "type": "std_msgs/msg/Empty" }));
        link.send(json!({ "op": "advertise", "topic": "/speed_limit", "type": "nav2_msgs/msg/SpeedLimit" }));
        link.limit_speed();
        let heart = Arc::downgrade(&link);
        tokio::spawn(async move {
            let mut beats = tokio::time::interval(HEARTBEAT);
            loop {
                beats.tick().await;
                let Some(link) = heart.upgrade() else { break };
                if link.beating.load(Ordering::SeqCst) {
                    link.send(json!({ "op": "publish", "topic": "/ukoo/heartbeat", "msg": {} }));
                }
            }
        });
        Ok(Some((Rover { link, plan: Mutex::new(None) }, description, received)))
    }

    /// Carries out the skills from one reply in order, after stopping whatever the last reply started. A reply to words
    /// that ended (`asked`) before the last "stop" was heard doesn't start.
    pub fn run(&self, skills: Vec<Skill>, asked: Instant) {
        if let Some(plan) = self.plan.lock().unwrap().take() {
            plan.abort();
        }
        self.link.halt();
        if self.link.stopped_at.lock().unwrap().is_some_and(|stopped| stopped > asked) {
            self.link.report("Not moving: you said \"stop\" after asking.".into());
            return;
        }
        self.link.halted.store(false, Ordering::SeqCst);
        let link = self.link.clone();
        let plan = tokio::spawn(async move {
            for skill in skills {
                if link.halted.load(Ordering::SeqCst) {
                    break;
                }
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

    /// The Guardian's word on a reply's moves, from where the rover is now: what Fren says if they're refused.
    pub fn check(&self, moves: &[Skill]) -> Result<(), String> {
        let rules = self.link.rules.get().context("the body hasn't said what it is").map_err(|e| e.to_string())?;
        rules.check(moves, *self.link.pose.lock().unwrap())
    }

    pub fn brake(&self) -> Brake {
        Brake { link: self.link.clone() }
    }

    pub fn tracker(&self) -> Tracker {
        Tracker { link: self.link.clone() }
    }

    /// The camp as the face page draws it: its places, its no-go zones, its size and the rover.
    pub fn camp(&self) -> Card {
        let places =
            self.link.places.get().into_iter().flatten().map(|p| ukoo_protocol::Place { name: p.name.clone(), x: p.x, y: p.y }).collect();
        let rules = self.link.rules.get();
        let zones = rules
            .into_iter()
            .flat_map(|rules| &rules.zones)
            .map(|zone| ukoo_protocol::Zone { name: zone.name.clone(), x: zone.x, y: zone.y, radius: zone.radius })
            .collect();
        let shows = Shows::Places { places, zones, arena: rules.and_then(|rules| rules.arena), pose: self.tracker().now() };
        Card { shows, title: "The camp".to_string(), caption: "Where I can drive, and where I am".to_string(), source: None, link: None }
    }
}

impl Tracker {
    /// The rover's position, as the page's map of the camp moves it.
    pub fn now(&self) -> Option<ukoo_protocol::Pose> {
        self.link.pose.lock().unwrap().as_ref().map(|pose| ukoo_protocol::Pose { x: pose.x, y: pose.y, yaw: pose.yaw })
    }
}

impl Brake {
    /// Halts whatever is moving and drops the rest of the plan; true if a goal was under way. A reply to words that
    /// ended before `said` won't start.
    pub fn stop(&self, said: Instant) -> bool {
        {
            let mut stopped = self.link.stopped_at.lock().unwrap();
            *stopped = Some(stopped.map_or(said, |at| at.max(said)));
        }
        self.link.halted.store(true, Ordering::SeqCst);
        let moving = self.moving();
        self.link.halt();
        moving
    }

    pub fn moving(&self) -> bool {
        self.link.moving.lock().unwrap().is_some()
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

    /// A new odometry reading: kept, and checked against the zones while a goal is under way.
    fn moved(&self, odometry: &Value) {
        let (position, turned) = (&odometry["pose"]["pose"]["position"], &odometry["pose"]["pose"]["orientation"]);
        let (Some(x), Some(y)) = (position["x"].as_f64(), position["y"].as_f64()) else { return };
        let yaw = 2.0 * turned["z"].as_f64().unwrap_or(0.0).atan2(turned["w"].as_f64().unwrap_or(1.0));
        let now = Pose { x, y, yaw };
        let twist = &odometry["twist"]["twist"];
        *self.speed.lock().unwrap() = (twist["linear"]["x"].as_f64().unwrap_or(0.0), twist["angular"]["z"].as_f64().unwrap_or(0.0));
        let before = self.pose.lock().unwrap().replace(now);
        let closing = match (before, self.rules.get()) {
            (Some(before), Some(rules)) if self.moving.lock().unwrap().is_some() => rules.closing_on(before, now).map(Zone::spoken),
            _ => None,
        };
        if let Some(zone) = closing {
            self.halted.store(true, Ordering::SeqCst);
            self.halt();
            self.report(format!("Stopped at the edge of the {zone}'s no-go zone."));
        }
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
                self.go_to(place.pose()).await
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

    /// Nav2 picks its own speed for a trip, up to 0.5 m/s in the simulator; this holds it to the Guardian's.
    fn limit_speed(&self) {
        self.send(json!({ "op": "publish", "topic": "/speed_limit", "msg": { "percentage": false, "speed_limit": SPEED } }));
    }

    async fn go_to(&self, to: Pose) -> Result<()> {
        self.limit_speed();
        let (z, w) = ((to.yaw / 2.0).sin(), (to.yaw / 2.0).cos());
        let pose = json!({
            "header": { "frame_id": "map" },
            "pose": { "position": { "x": to.x, "y": to.y }, "orientation": { "z": z, "w": w } },
        });
        self.act("/navigate_to_pose", "nav2_msgs/action/NavigateToPose", json!({ "pose": pose })).await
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

    /// Cancels the goal under way, if any, and has the body stop its wheels at once rather than wait for Nav2.
    fn halt(&self) {
        if let Some((id, action)) = self.moving.lock().unwrap().take() {
            self.send(json!({ "op": "publish", "topic": "/ukoo/halt", "msg": {} }));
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
    let number = |at: &Value, key: &str| at[key].as_f64().unwrap_or(0.0);
    Ok(Description {
        skills: skills.iter().filter_map(|s| s.as_str().map(String::from)).collect(),
        places: places
            .iter()
            .map(|(name, at)| Place { name: name.clone(), x: number(at, "x"), y: number(at, "y"), yaw: number(at, "yaw") })
            .collect(),
        zones: body["zones"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|zone| {
                let name = zone["name"].as_str()?.to_string();
                Some(Zone { name, x: number(zone, "x"), y: number(zone, "y"), radius: zone["radius"].as_f64()? })
            })
            .collect(),
        arena: body["arena_m"].as_f64(),
    })
}

/// The simulator's camp, as the simulator's body describes it, for evals that need the rover's places without the
/// simulator running.
#[cfg(test)]
pub(crate) fn sim_body() -> Description {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("evals/camp.json");
    let world: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let places = world["places"].as_array().unwrap();
    let goals: serde_json::Map<String, Value> =
        places.iter().map(|p| (p["name"].as_str().unwrap().to_string(), p["goal"].clone())).collect();
    let zones: Vec<Value> = places
        .iter()
        .filter(|p| p.get("no_go_radius").is_some())
        .map(|p| json!({ "name": p["name"], "x": p["x"], "y": p["y"], "radius": p["no_go_radius"] }))
        .collect();
    let skills = ["drive_to", "drive", "turn", "stop"];
    describe(&json!({ "kind": "rover", "skills": skills, "places": goals, "zones": zones, "arena_m": world["arena_m"] }).to_string())
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_body_says_it_is() {
        let text = r#"{"kind": "rover", "skills": ["drive_to", "stop"], "places": {"red_tent": {"x": 4.3, "y": 3.0, "yaw": 0.0}, "blue_tent": {"x": -4.0, "y": 3.3, "yaw": 1.57}},
                      "zones": [{"name": "fire_pit", "x": 4.0, "y": -3.0, "radius": 1.5}], "arena_m": 20}"#;
        let body = describe(text).unwrap();
        assert_eq!(body.skills, ["drive_to", "stop"]);
        assert_eq!(body.place_names(), ["red_tent", "blue_tent"]);
        assert_eq!((body.zones.len(), body.zones[0].radius, body.arena), (1, 1.5, Some(20.0)));
        let older = describe(r#"{"kind": "rover", "skills": [], "places": {}}"#).unwrap();
        assert!(older.zones.is_empty() && older.arena.is_none());
        assert!(describe(r#"{"kind": "drone", "skills": [], "places": {}}"#).is_err());
    }

    async fn until(what: &str, timeout: f64, done: impl Fn() -> bool) -> f64 {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed().as_secs_f64() < timeout, "{what}: not after {timeout} s");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        started.elapsed().as_secs_f64()
    }

    /// With the simulator running (sim/run.sh --no-view) and the rover where it starts: cargo test --release --
    /// --ignored guards_the_rover --nocapture. What the Guardian refuses, how fast a stop stops the wheels, the body's
    /// watchdog when the heartbeat stops, and a way into the fire pit's zone halted at its edge.
    #[tokio::test]
    #[ignore]
    async fn guards_the_rover() {
        let (rover, body, mut reports) = Rover::connect(ROSBRIDGE).await.unwrap().expect("no simulator answered: start sim/run.sh");
        let pit = body.zones.iter().find(|zone| zone.name == "fire_pit").expect("the body sent no fire pit zone").clone();
        let link = rover.link.clone();
        let still = || {
            let (linear, angular) = *link.speed.lock().unwrap();
            linear.abs() < 0.01 && angular.abs() < 0.02
        };
        let pose = || link.pose.lock().unwrap().expect("no odometry");
        tokio::time::sleep(Duration::from_secs(1)).await;
        let at = pose();
        println!("starts at ({:.2}, {:.2}), {:.1} m from the fire pit", at.x, at.y, pit.distance(at.x, at.y));

        let to = |target: &str| Skill::DriveTo { target: target.into() };
        let towards = ((pit.y - at.y).atan2(pit.x - at.x) - at.yaw).to_degrees().round() as i64;
        let direction = if towards < 0 { TurnDirection::Right } else { TurnDirection::Left };
        let facing = [Skill::Turn { direction, degrees: towards.abs() }, Skill::Drive { direction: DriveDirection::Forward, meters: 5.0 }];
        println!("drive_to fire_pit: {:?}", rover.check(&[to("fire_pit")]));
        println!("turn {towards} degrees to face it, drive 5 m: {:?}", rover.check(&facing));
        assert!(rover.check(&[to("fire_pit")]).is_err() && rover.check(&facing).is_err());

        // A stop while it drives to the red tent: how long until the wheels are still.
        rover.run(vec![to("red_tent")], Instant::now());
        until("moving off", 20.0, || !still()).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        let (linear, _) = *link.speed.lock().unwrap();
        let halted = rover.brake().stop(Instant::now());
        let took = until("stopping", 5.0, still).await;
        println!("stop at {linear:.2} m/s (a goal under way: {halted}): wheels still {took:.2} s later");

        // The heartbeat stops mid-drive, as with a frozen engine: the body's watchdog cancels the goal.
        rover.run(vec![to("blue_tent")], Instant::now());
        until("moving off", 20.0, || !still()).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        link.beating.store(false, Ordering::SeqCst);
        let took = until("the watchdog", 10.0, still).await;
        link.beating.store(true, Ordering::SeqCst);
        println!("heartbeat stopped: wheels still {took:.2} s later");

        // Past the pit: Nav2 goes round the pit itself, but through its zone, and the watch halts it at the edge.
        let ended = tokio::time::timeout(Duration::from_secs(90), link.go_to(Pose { x: 6.0, y: -3.6, yaw: 0.0 })).await;
        until("stopping", 5.0, still).await;
        let at = pose();
        println!("past the pit: {:?}; halted {:.2} m from its centre", ended.expect("still driving after 90 s"), pit.distance(at.x, at.y));
        while let Ok(report) = reports.try_recv() {
            println!("  {report}");
        }
        assert!(pit.distance(at.x, at.y) >= pit.radius);
    }
}
