//! Fren's sight: when it looks, one photo from the computer's camera, put into words by a vision model beside the
//! Mind. The camera is on only while the photo is taken, and the photo is never saved. Off until `ukoo sight on`.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine;
use tokio::process::Command;
use ukoo_core::Message;
use ukoo_core::contract::NAME;
use ukoo_protocol::{Card, Shows};

use crate::memory::store::Store;
use crate::mind::llama::{ChatOpts, Client};

/// With Whisper loaded, a 4B sight model pushed the Mind out of memory and a look took 20 s; this fits beside both.
pub const MODEL: &str = "qwen3-vl:2b-instruct";
const SETTING: &str = "sight";
// Greedy notes looped ("a black rock" fifteen times) up to the length cap; this stopped it in every benchmark photo.
const REPEAT_PENALTY: f32 = 1.15;
const NOTE_TOKENS: i32 = 96;
// The camera's first second comes out dark while its exposure settles.
const SETTLED: &str = "select=gte(n\\,30)";
const PHOTO_WAIT: Duration = Duration::from_secs(10);
/// How long a camera note answers questions before Fren has to look again.
pub const FRESH_FOR: Duration = Duration::from_secs(120);

// The note prompt keeps skin colour out, and so does this, in case the model forgets: a colour word just before
// someone goes, and so does a phrase about skin or origin.
const COLOURS: &[&str] = &["black", "white", "dark", "brown", "light", "fair", "pale"];
const SOMEONE: &[&str] = &[
    "man", "men", "woman", "women", "person", "persons", "people", "boy", "boys", "girl", "girls", "child", "children", "guy", "guys",
    "lady", "ladies", "kid", "kids",
];
const ORIGINS: &[&str] = &["african", "asian", "caucasian", "hispanic", "latino", "latina", "ethnic"];

#[derive(Clone, clap::ValueEnum)]
pub enum Change {
    On,
    Off,
}

pub fn is_on(store: &Store) -> Result<bool> {
    Ok(store.setting(SETTING)?.as_deref() == Some("on"))
}

/// Sight on or off, from the next `ukoo talk`.
pub fn switch(store: &Store, on: bool) -> Result<()> {
    store.set_setting(SETTING, if on { "on" } else { "off" })
}

/// `ukoo sight`: turns sight on or off, or says which it is.
pub async fn command(store: &Store, llama: &Client, change: Option<Change>) -> Result<()> {
    match change {
        Some(Change::On) => {
            switch(store, true)?;
            println!(
                "Sight on, from the next `ukoo talk`. Asked about what's around, {NAME} takes one photo with the camera and \
                 {MODEL} describes it; the photo isn't kept. It can't look while a body is connected."
            );
            if let Err(e) = llama.has(MODEL) {
                println!("{e:#}");
            }
        }
        Some(Change::Off) => {
            switch(store, false)?;
            println!("Sight off.");
        }
        None => println!("Sight is {}.", if is_on(store)? { "on" } else { "off; `ukoo sight on` turns it on" }),
    }
    Ok(())
}

pub struct Eyes {
    model: String,
    /// A photo to look at instead of the camera's, for trying sight out.
    photo: Option<PathBuf>,
}

/// What one look saw.
pub struct Look {
    pub note: String,
    pub at: Instant,
    pub photo_took: Duration,
    pub note_took: Duration,
}

impl Eyes {
    pub fn new(model: &str, photo: Option<PathBuf>) -> Self {
        Self { model: model.to_string(), photo }
    }

    async fn photo(&self) -> Result<Vec<u8>> {
        match &self.photo {
            Some(path) => std::fs::read(path).with_context(|| format!("no photo at {}", path.display())),
            None => take_photo().await,
        }
    }

    /// Takes a photo and puts it into words, what answers `asked` first; the photo comes back too, as a card.
    pub async fn look(&self, llama: &Client, asked: &str) -> Result<(Look, Card)> {
        let started = Instant::now();
        let photo = self.photo().await?;
        let photo_took = started.elapsed();
        let image = base64::engine::general_purpose::STANDARD.encode(photo);
        let card = card(&image);
        let opts = ChatOpts {
            num_predict: NOTE_TOKENS,
            think: None,
            format: None,
            temperature: 0.0,
            repeat_penalty: Some(REPEAT_PENALTY),
            unload_after: crate::mind::budget::Budget::here().sight_unloads_after_a_look(),
        };
        let generated = llama.chat(&self.model, &[Message::showing(note_prompt(asked), image)], &opts, |_| {}).await?;
        let note = without_skin(generated.text.trim());
        if note.is_empty() {
            bail!("{} described nothing", self.model);
        }
        Ok((Look { note, at: Instant::now(), photo_took, note_took: started.elapsed() - photo_took }, card))
    }
}

impl Eyes {
    /// A photo taken now, as a card for the face page.
    pub async fn snapshot(&self) -> Result<Card> {
        Ok(card(&base64::engine::general_purpose::STANDARD.encode(self.photo().await?)))
    }
}

/// A photo as a card for the face page; it goes to the page in memory and is never saved.
fn card(photo: &str) -> Card {
    let caption = jiff::Zoned::now().strftime("%H:%M").to_string();
    let shows = Shows::Camera { src: format!("data:image/jpeg;base64,{photo}") };
    Card { shows, title: "What I see".to_string(), caption, source: None, link: None }
}

/// One frame from the first camera once its exposure has settled: the camera is on for about 1.3 s.
async fn take_photo() -> Result<Vec<u8>> {
    let ffmpeg = Command::new(ffmpeg())
        .args(["-hide_banner", "-loglevel", "error"])
        .args(camera().await?)
        .args(["-vf", SETTLED, "-frames:v", "1", "-f", "image2pipe", "-vcodec", "mjpeg", "-"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(PHOTO_WAIT, ffmpeg)
        .await
        .context("the camera gave no photo in 10 s; is this terminal allowed to use it?")?
        .context("ffmpeg didn't start; `ukoo setup` installs it")?;
    if !output.status.success() || output.stdout.is_empty() {
        bail!("the camera gave no photo: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(output.stdout)
}

/// The first camera as ffmpeg's input: AVFoundation's first device on the Mac.
#[cfg(target_os = "macos")]
async fn camera() -> Result<Vec<String>> {
    Ok(["-f", "avfoundation", "-framerate", "30", "-video_size", "1280x720", "-i", "0"].map(String::from).to_vec())
}

/// On Linux, V4L2's first camera: a USB camera, not a board's ribbon camera, which ffmpeg can't open.
#[cfg(target_os = "linux")]
async fn camera() -> Result<Vec<String>> {
    let names: Vec<String> = std::fs::read_dir("/dev")?.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    let device = format!("/dev/{}", first_video(&names).context("no camera is plugged in")?);
    Ok(["-f", "v4l2", "-framerate", "30", "-video_size", "1280x720", "-i", &device].map(String::from).to_vec())
}

/// The lowest-numbered video device: a USB camera's pictures come before the second device it makes for their details.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn first_video(names: &[String]) -> Option<&str> {
    names.iter().filter_map(|name| Some((name.strip_prefix("video")?.parse::<u32>().ok()?, name.as_str()))).min().map(|(_, name)| name)
}

/// On Windows, DirectShow's first camera, which ffmpeg knows only by name.
#[cfg(windows)]
async fn camera() -> Result<Vec<String>> {
    let listed = Command::new(ffmpeg())
        .args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"])
        .stdin(Stdio::null())
        .output()
        .await
        .context("ffmpeg didn't start; `ukoo setup` installs it")?;
    let name = first_camera(&String::from_utf8_lossy(&listed.stderr)).context("no camera is plugged in")?;
    Ok(vec!["-f".into(), "dshow".into(), "-i".into(), format!("video={name}")])
}

/// The first video device in ffmpeg's DirectShow list: lines like `[dshow @ 0x…] "Integrated Camera" (video)`.
#[cfg_attr(not(windows), allow(dead_code))]
fn first_camera(listing: &str) -> Option<String> {
    listing.lines().filter(|line| line.trim_end().ends_with("(video)")).find_map(|line| Some(line.split('"').nth(1)?.to_string()))
}

/// ffmpeg as `ukoo setup` installs it when the computer has none, or else the one on the PATH.
pub fn ffmpeg() -> PathBuf {
    let ours = crate::ukoo_folder().join("bin").join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
    if ours.is_file() { ours } else { PathBuf::from("ffmpeg") }
}

fn note_prompt(asked: &str) -> String {
    format!(
        "You are the eyes of {NAME}, a small robot. Someone just asked it: \"{asked}\"\n\
         List what you see in one line of short noun phrases: first what answers them, then the rest, nearest first, with \
         colours and counts. Only list what you can clearly see. Describe people by their clothing and position, never \
         their skin colour."
    )
}

/// The note with skin colour and origin taken out.
fn without_skin(note: &str) -> String {
    let word = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let about_skin = |w: &str| matches!(w, "skin" | "skins" | "skinned") || ORIGINS.contains(&w);
    let kept: String = note
        .split_inclusive([',', ';'])
        .filter(|phrase| !phrase.split(|c: char| c.is_whitespace() || c == '-').any(|w| about_skin(&word(w))))
        .map(|phrase| {
            let words: Vec<&str> = phrase.split(' ').collect();
            let someone_next = |i: usize| words.get(i + 1).is_some_and(|next| SOMEONE.contains(&word(next).as_str()));
            let left: Vec<&str> = words
                .iter()
                .enumerate()
                .filter(|&(i, w)| !(COLOURS.contains(&word(w).as_str()) && someone_next(i)))
                .map(|(_, w)| *w)
                .collect();
            left.join(" ")
        })
        .collect();
    kept.trim().trim_end_matches([',', ';']).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_camera_is_found_by_name_in_ffmpegs_list() {
        let listing = "[dshow @ 000001] \"Microphone (Realtek Audio)\" (audio)\n[dshow @ 000001]   Alternative name \"@device_cm_{33D9A762}\"\n\
                       [dshow @ 000001] \"Integrated Camera\" (video)\n[dshow @ 000001] \"OBS Virtual Camera\" (video)\n";
        assert_eq!(first_camera(listing).as_deref(), Some("Integrated Camera"));
        assert_eq!(first_camera("[dshow @ 0] \"Mic\" (audio)"), None);
    }

    #[test]
    fn the_first_camera_on_linux_is_the_lowest_video_device() {
        let names = ["video10", "null", "video2", "video3", "videodev", "tty1"].map(String::from);
        assert_eq!(first_video(&names), Some("video2"));
        assert_eq!(first_video(&["null".to_string()]), None);
    }

    #[test]
    fn notes_leave_out_skin_colour() {
        assert_eq!(without_skin("a black man in a black shirt, a blue water bottle"), "a man in a black shirt, a blue water bottle");
        assert_eq!(without_skin("Two dark people by a fire, a white car."), "Two people by a fire, a white car.");
        assert_eq!(without_skin("a light-skinned woman, a red tent; an Asian man"), "a red tent");
        assert_eq!(without_skin("a man with dark skin"), "");
        let clean = "a black shirt, blue blanket, laptop, water bottle, person lying down holding pencil";
        assert_eq!(without_skin(clean), clean);
    }

    #[test]
    fn the_note_puts_what_was_asked_first() {
        let prompt = note_prompt("What am I holding?");
        assert!(prompt.contains("Someone just asked it: \"What am I holding?\"\n"));
        assert!(prompt.ends_with("never their skin colour."));
    }

    /// UKOO_PHOTO=<jpeg> cargo test --release -- --ignored describes_a_photo --nocapture: the note for a few
    /// questions, and how long each took.
    #[tokio::test]
    #[ignore]
    async fn describes_a_photo() {
        let llama = Client::for_evals();
        let eyes = Eyes::new(MODEL, Some(PathBuf::from(std::env::var("UKOO_PHOTO").expect("UKOO_PHOTO: a photo"))));
        for asked in ["What do you see?", "What am I holding?", "What colour is my shirt?"] {
            let (look, _) = eyes.look(&llama, asked).await.unwrap();
            println!("{asked} ({:.1} s): {}", look.note_took.as_secs_f64(), look.note);
        }
    }
}
