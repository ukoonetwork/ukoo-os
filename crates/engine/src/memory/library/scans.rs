//! Reading the words off a scanned page (LIBRARY.md, section 3): a page's picture in, its lines of words out.
//! PaddleOCR's English models (PP-OCRv3, Apache 2.0, as RapidOCR converted them to ONNX) on the ONNX Runtime the
//! engine ships: one maps where the lines of text are, the other reads each line.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, ensure};
use ort::session::Session;
use ort::value::Tensor;
use ukoo_core::library::pdf::Place;

use super::files::Picture;
use crate::audio::onnx;

const MODELS: &str = "ocr/en_PP-OCRv3";
const FINDER: &str = "en_PP-OCRv3_det_infer.onnx";
const READER: &str = "en_PP-OCRv3_rec_infer.onnx";

// The finder sees the page scaled so no side is longer than LONGEST or, short of that, shorter than SHORTEST, its
// sides padded to a multiple of STEP.
const LONGEST: f32 = 2400.0;
const SHORTEST: f32 = 736.0;
const STEP: usize = 32;
// ImageNet's normalization, in the blue, green, red order of the OpenCV pictures PaddleOCR trained on.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];
// PaddleOCR's settings: the chance that marks text on the finder's map, the mean a region needs to be a line, how much
// a line's box is grown and the shortest side a box can have.
const TEXT: f32 = 0.3;
const SURE_REGION: f32 = 0.6;
const GROWTH: f32 = 1.5;
const SMALLEST: f32 = 3.0;
// Only regions this many times longer than high, turned less than MOST_TURN radians, tell how the page is turned.
const LONG_REGION: f64 = 5.0;
const MOST_TURN: f32 = 0.2;
// The reader takes lines 48 pixels high and at least 320 wide, a few at a time, as PaddleOCR feeds it.
const LINE: usize = 48;
const NARROWEST: usize = 320;
const WIDEST: usize = 100 * LINE;
const BATCH: usize = 6;
// Scans are read when nobody's talking, so they take up to this many cores: reading lines on one took 6 s a page.
const THREADS: usize = 4;
// A line this many times longer than high is running text, which tells columns apart.
const LONG_LINE: f32 = 5.0;
// Columns have at least this many long lines on each side of their gutter, which one long line in CROSSING, or
// CROSSERS of them on a short page, may cross: titles, running heads and feet.
const COLUMN_LINES: usize = 2;
const CROSSING: usize = 20;
const CROSSERS: usize = 4;

/// A line of words read off a page: where it is in the picture's pixels, from the top left, and how sure the reader was
/// of it, 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanLine {
    pub words: String,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub sure: f32,
}

/// Whether the text recognition models are here: without them scans wait for `ukoo setup`, rather than fail page by page.
pub fn ready() -> bool {
    let folder = crate::models_folder().join(MODELS);
    folder.join(FINDER).exists() && folder.join(READER).exists()
}

/// The lines of words on a page's picture, in reading order: top to bottom, and columns left then right.
pub fn lines(picture: &Picture) -> Result<Vec<ScanLine>> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    ensure!(
        width > 0 && height > 0 && picture.rgba.len() == width * height * 4,
        "a picture {width} by {height} pixels can't hold {} bytes",
        picture.rgba.len()
    );
    static LOADED: Mutex<Option<Models>> = Mutex::new(None);
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if loaded.is_none() {
        *loaded = Some(Models::load(&crate::models_folder().join(MODELS))?);
    }
    let models = loaded.as_mut().context("the text recognition models didn't load")?;
    let (found, turn) = models.find(picture)?;
    let read = models.read(picture, &found, turn)?;
    let (found, read): (Vec<Found>, Vec<(String, f32)>) = found.into_iter().zip(read).filter(|(_, (words, _))| !words.is_empty()).unzip();
    let places: Vec<Place> = found.iter().map(|line| line.level(turn)).collect();
    Ok(reading_order(&places)
        .into_iter()
        .map(|i| {
            let Place { left, right, top, bottom } = found[i].upright(turn, width as f32, height as f32);
            ScanLine { words: read[i].0.clone(), left, right, top, bottom, sure: read[i].1 }
        })
        .collect())
}

struct Models {
    finder: Session,
    reader: Session,
    characters: Vec<char>,
}

impl Models {
    fn load(folder: &Path) -> Result<Models> {
        let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get().min(THREADS));
        let finder = onnx::session_on(&folder.join(FINDER), threads).context("the text finder didn't load")?;
        let reader = onnx::session_on(&folder.join(READER), threads).context("the text reader didn't load")?;
        let list = reader.metadata()?.custom("character").context("the text reader carries no list of its characters")?;
        Ok(Models { finder, reader, characters: characters(&list) })
    }

    /// The lines the finder sees on `picture`, in its pixels, and how far the page is turned.
    fn find(&mut self, picture: &Picture) -> Result<(Vec<Found>, f32)> {
        let scale = finder_scale(picture.width as f32, picture.height as f32);
        let padded = |side: u32| ((side as f32 * scale).round() as usize).max(1).div_ceil(STEP) * STEP;
        let (width, height) = (padded(picture.width), padded(picture.height));
        let input = finder_input(picture, scale, width, height);
        let outputs = self.finder.run(ort::inputs![Tensor::from_array(([1usize, 3, height, width], input))?])?;
        let (_, map) = outputs[0].try_extract_tensor::<f32>()?;
        ensure!(map.len() == width * height, "the text finder gave {} chances for {width} by {height} pixels", map.len());
        let regions = regions(map, width);
        let turn = turn(&regions);
        Ok((found(&regions, turn).into_iter().map(|line| line.scaled(1.0 / scale)).collect(), turn))
    }

    /// What the reader reads on each of `lines`, and how sure it is of it.
    fn read(&mut self, picture: &Picture, lines: &[Found], turn: f32) -> Result<Vec<(String, f32)>> {
        let widths: Vec<usize> = lines.iter().map(Found::width).collect();
        let mut by_width: Vec<usize> = (0..lines.len()).collect();
        by_width.sort_by_key(|&i| widths[i]);
        let mut read = vec![(String::new(), 0.0); lines.len()];
        for batch in by_width.chunks(BATCH) {
            let width = batch.iter().map(|&i| widths[i]).max().unwrap_or(0).max(NARROWEST);
            let size = 3 * LINE * width;
            let mut input = vec![0.0; batch.len() * size];
            for (&i, slot) in batch.iter().zip(input.chunks_mut(size)) {
                draw_line(picture, &lines[i], turn, widths[i], slot, width);
            }
            let outputs = self.reader.run(ort::inputs![Tensor::from_array(([batch.len(), 3, LINE, width], input))?])?;
            let (shape, chances) = outputs[0].try_extract_tensor::<f32>()?;
            let classes = self.characters.len();
            ensure!(
                shape.len() == 3 && shape[2] as usize == classes && shape[1] > 0,
                "the text reader gave chances shaped {:?} for {classes} characters",
                &shape[..]
            );
            for (&i, line) in batch.iter().zip(chances.chunks(shape[1] as usize * classes)) {
                let (words, sure) = decode(line, &self.characters);
                read[i] = (spaced(&words), sure);
            }
        }
        Ok(read)
    }
}

/// How much the finder's copy of a `width` by `height` page is scaled.
fn finder_scale(width: f32, height: f32) -> f32 {
    (SHORTEST / width.min(height)).max(1.0).min(LONGEST / width.max(height))
}

/// The page as the finder takes it: scaled by `scale` into the top left of a white `width` by `height`, normalized, a
/// plane for each colour.
fn finder_input(picture: &Picture, scale: f32, width: usize, height: usize) -> Vec<f32> {
    let plane = width * height;
    let mut input = vec![0.0; 3 * plane];
    let (drawn_width, drawn_height) = (picture.width as f32 * scale, picture.height as f32 * scale);
    for y in 0..height {
        for x in 0..width {
            let inside = (x as f32) < drawn_width && (y as f32) < drawn_height;
            let colour = if inside { sample(picture, (x as f32 + 0.5) / scale - 0.5, (y as f32 + 0.5) / scale - 0.5) } else { [255.0; 3] };
            for (c, value) in colour.into_iter().enumerate() {
                input[c * plane + y * width + x] = (value / 255.0 - MEAN[c]) / SPREAD[c];
            }
        }
    }
    input
}

/// The picture's blue, green and red, on white, at a point between pixels, counted from the first pixel's middle.
fn sample(picture: &Picture, x: f32, y: f32) -> [f32; 3] {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let (x, y) = (x.clamp(0.0, (width - 1) as f32), y.clamp(0.0, (height - 1) as f32));
    let (left, top) = (x as usize, y as usize);
    let (right, bottom) = ((left + 1).min(width - 1), (top + 1).min(height - 1));
    let (across, down) = (x - left as f32, y - top as f32);
    let pixel = |x: usize, y: usize| -> [f32; 3] {
        let rgba = &picture.rgba[(y * width + x) * 4..][..4];
        let alpha = rgba[3] as f32 / 255.0;
        let on_white = |value: u8| value as f32 * alpha + 255.0 * (1.0 - alpha);
        [on_white(rgba[2]), on_white(rgba[1]), on_white(rgba[0])]
    };
    let (a, b, c, d) = (pixel(left, top), pixel(right, top), pixel(left, bottom), pixel(right, bottom));
    std::array::from_fn(|i| {
        let upper = a[i] + (b[i] - a[i]) * across;
        let lower = c[i] + (d[i] - c[i]) * across;
        upper + (lower - upper) * down
    })
}

/// A patch of the finder's map where it saw text: its pixels' middles, and the mean of its chances.
struct Region {
    pixels: Vec<(f32, f32)>,
    chance: f32,
}

/// The patches of `map`, a grid `width` wide, over TEXT, each pixel joined to the ones beside, above and below it.
fn regions(map: &[f32], width: usize) -> Vec<Region> {
    let mut seen = vec![false; map.len()];
    let mut regions = Vec::new();
    let mut open = Vec::new();
    for (start, &chance) in map.iter().enumerate() {
        if seen[start] || chance <= TEXT {
            continue;
        }
        seen[start] = true;
        open.push(start);
        let (mut pixels, mut sum) = (Vec::new(), 0.0);
        while let Some(at) = open.pop() {
            let (x, y) = (at % width, at / width);
            pixels.push((x as f32 + 0.5, y as f32 + 0.5));
            sum += map[at];
            let beside = [at.checked_sub(1).filter(|_| x > 0), (x + 1 < width).then_some(at + 1), at.checked_sub(width), Some(at + width)];
            for next in beside.into_iter().flatten().filter(|&next| next < map.len()) {
                if !seen[next] && map[next] > TEXT {
                    seen[next] = true;
                    open.push(next);
                }
            }
        }
        regions.push(Region { chance: sum / pixels.len() as f32, pixels });
    }
    regions
}

/// How far the page's lines are turned, in radians clockwise: the middle turn of its long regions, weighed by size.
fn turn(regions: &[Region]) -> f32 {
    let mut turns: Vec<(f32, usize)> = regions
        .iter()
        .filter_map(|region| {
            let count = region.pixels.len() as f64;
            let (sum_x, sum_y) = region.pixels.iter().fold((0.0, 0.0), |(x, y), &(px, py)| (x + px as f64, y + py as f64));
            let (middle_x, middle_y) = (sum_x / count, sum_y / count);
            let (xx, yy, xy) = region.pixels.iter().fold((0.0, 0.0, 0.0), |(xx, yy, xy), &(x, y)| {
                let (dx, dy) = (x as f64 - middle_x, y as f64 - middle_y);
                (xx + dx * dx, yy + dy * dy, xy + dx * dy)
            });
            let spread = ((xx - yy) * (xx - yy) / 4.0 + xy * xy).sqrt();
            let (major, minor) = ((xx + yy) / 2.0 + spread, (xx + yy) / 2.0 - spread);
            let turn = (0.5 * (2.0 * xy).atan2(xx - yy)) as f32;
            (minor > 0.0 && major >= LONG_REGION * LONG_REGION * minor && turn.abs() < MOST_TURN).then_some((turn, region.pixels.len()))
        })
        .collect();
    turns.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = turns.iter().map(|&(_, size)| size).sum::<usize>() / 2;
    let mut counted = 0;
    for (turn, size) in turns {
        counted += size;
        if counted > half {
            return turn;
        }
    }
    0.0
}

/// A line the finder found: its middle, its length along the page's turn and its height across it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Found {
    x: f32,
    y: f32,
    length: f32,
    height: f32,
}

impl Found {
    fn scaled(self, by: f32) -> Found {
        Found { x: self.x * by, y: self.y * by, length: self.length * by, height: self.height * by }
    }

    /// How wide the reader sees it, LINE pixels high.
    fn width(&self) -> usize {
        ((LINE as f32 * self.length / self.height).ceil() as usize).clamp(1, WIDEST)
    }

    /// Where it is on the page turned level.
    fn level(&self, turn: f32) -> Place {
        let (sin, cos) = turn.sin_cos();
        let (along, across) = (self.x * cos + self.y * sin, self.y * cos - self.x * sin);
        let (half_length, half_height) = (self.length / 2.0, self.height / 2.0);
        Place { left: along - half_length, right: along + half_length, top: across - half_height, bottom: across + half_height }
    }

    /// The upright box around it, inside a `width` by `height` picture.
    fn upright(&self, turn: f32, width: f32, height: f32) -> Place {
        let (sin, cos) = (turn.sin().abs(), turn.cos().abs());
        let (reach_x, reach_y) = ((cos * self.length + sin * self.height) / 2.0, (sin * self.length + cos * self.height) / 2.0);
        Place {
            left: (self.x - reach_x).clamp(0.0, width),
            right: (self.x + reach_x).clamp(0.0, width),
            top: (self.y - reach_y).clamp(0.0, height),
            bottom: (self.y + reach_y).clamp(0.0, height),
        }
    }
}

/// The lines among `regions`: the smallest box along `turn` around each region the finder was sure enough of, grown.
fn found(regions: &[Region], turn: f32) -> Vec<Found> {
    let (sin, cos) = turn.sin_cos();
    regions
        .iter()
        .filter(|region| region.chance >= SURE_REGION)
        .filter_map(|region| {
            let (mut along, mut across) = ((f32::MAX, f32::MIN), (f32::MAX, f32::MIN));
            for &(x, y) in &region.pixels {
                let (a, c) = (x * cos + y * sin, y * cos - x * sin);
                along = (along.0.min(a), along.1.max(a));
                across = (across.0.min(c), across.1.max(c));
            }
            let (length, height) = (along.1 - along.0 + 1.0, across.1 - across.0 + 1.0);
            if length.min(height) < SMALLEST {
                return None;
            }
            let (length, height) = grown(length, height);
            if length.min(height) < SMALLEST + 2.0 {
                return None;
            }
            let (a, c) = ((along.0 + along.1) / 2.0, (across.0 + across.1) / 2.0);
            Some(Found { x: a * cos - c * sin, y: a * sin + c * cos, length, height })
        })
        .collect()
}

/// A `length` by `height` box grown on every side by its area times GROWTH over its edge, as PaddleOCR's unclip grows it:
/// the finder marks only the middle of a line's letters.
fn grown(length: f32, height: f32) -> (f32, f32) {
    let by = length * height * GROWTH / (2.0 * (length + height));
    (length + 2.0 * by, height + 2.0 * by)
}

/// `line` of `picture` drawn level into the reader's input: the first `width` of `stride` columns, LINE high, from -1 to 1
/// in a blue, a green and a red plane.
fn draw_line(picture: &Picture, line: &Found, turn: f32, width: usize, input: &mut [f32], stride: usize) {
    let (sin, cos) = turn.sin_cos();
    let plane = LINE * stride;
    // Several looks a pixel where a line is shrunk, so thin strokes between them aren't lost.
    let looks = (line.height / LINE as f32).ceil().max(1.0) as usize;
    let each = 1.0 / (looks * looks) as f32;
    let mut pixels = Vec::with_capacity(LINE * width);
    for y in 0..LINE {
        for x in 0..width {
            let mut colour = [0.0; 3];
            for look in 0..looks * looks {
                let along = ((x as f32 + ((look % looks) as f32 + 0.5) / looks as f32) / width as f32 - 0.5) * line.length;
                let across = ((y as f32 + ((look / looks) as f32 + 0.5) / looks as f32) / LINE as f32 - 0.5) * line.height;
                let seen = sample(picture, line.x + along * cos - across * sin - 0.5, line.y + along * sin + across * cos - 0.5);
                for (sum, value) in colour.iter_mut().zip(seen) {
                    *sum += value * each;
                }
            }
            pixels.push(colour);
        }
    }
    let (ink, paper) = ink_and_paper(&pixels);
    for (at, colour) in pixels.into_iter().enumerate() {
        for (c, value) in colour.into_iter().enumerate() {
            input[c * plane + at / width * stride + at % width] = ((value - ink) / (paper - ink)).clamp(0.0, 1.0) * 2.0 - 1.0;
        }
    }
}

// A line's ink is as dark as the darkest INK_SHARE of its pixels. Its paper is the commonest grey in its lighter half,
// and its white is that less PAPER_SPREAD times the paper's spread, so a scan's speckled paper reads as clean white: on
// grey paper with faded ink, speckle hid the gaps between words. With less than LEAST_CONTRAST between ink and white
// the line is left as it is.
const INK_SHARE: f32 = 0.02;
const PAPER_SPREAD: f32 = 1.5;
const SPREAD_HEIGHT: f32 = 0.6065;
const LEAST_CONTRAST: f32 = 64.0;

/// How dark a line's ink is and from what grey its paper counts as white, from 0 to 255.
fn ink_and_paper(pixels: &[[f32; 3]]) -> (f32, f32) {
    let mut counts = [0usize; 256];
    for pixel in pixels {
        counts[(pixel.iter().sum::<f32>() / 3.0).clamp(0.0, 255.0) as usize] += 1;
    }
    let level = |share: f32| {
        let wanted = (share * pixels.len() as f32) as usize;
        let mut seen = 0;
        counts.iter().position(|&count| {
            seen += count;
            seen > wanted
        })
    };
    let (Some(ink), Some(middle)) = (level(INK_SHARE), level(0.5)) else { return (0.0, 255.0) };
    let paper = (middle..256).max_by_key(|&grey| (counts[grey], grey)).unwrap_or(middle);
    // The paper's spread: how far below its commonest grey the counts fall to SPREAD_HEIGHT of that grey's, which is one
    // spread for grain like a bell curve, and works on paper scanned as pure white too, which has no lighter side.
    let peak = counts[paper] as f32;
    let spread = (0..paper).rev().find(|&grey| (counts[grey] as f32) < SPREAD_HEIGHT * peak).map_or(0, |grey| paper - grey) as f32;
    let white = paper as f32 - PAPER_SPREAD * spread;
    if white - ink as f32 >= LEAST_CONTRAST { (ink as f32, white) } else { (0.0, 255.0) }
}

/// The characters the reader's chances stand for, from the list the model carries: CTC's blank first and a space last,
/// as PaddleOCR reads it.
fn characters(list: &str) -> Vec<char> {
    let mut characters = vec!['\0'];
    characters.extend(list.lines().filter_map(|line| line.chars().next()));
    characters.push(' ');
    characters
}

/// The words in the reader's chances for one line, a row of one chance per character for each step along it, read as
/// CTC is greedily: each step's likeliest character, runs of one kept once, blanks dropped. How sure it is: the mean
/// chance of the characters kept.
fn decode(chances: &[f32], characters: &[char]) -> (String, f32) {
    let mut words = String::new();
    let (mut sum, mut kept, mut last) = (0.0, 0, 0);
    for step in chances.chunks(characters.len()) {
        let (best, chance) =
            step.iter().enumerate().fold((0, f32::MIN), |best, (i, &chance)| if chance > best.1 { (i, chance) } else { best });
        if best != 0 && best != last {
            words.push(characters[best]);
            sum += chance;
            kept += 1;
        }
        last = best;
    }
    (words.trim().to_string(), if kept == 0 { 0.0 } else { sum / kept as f32 })
}

/// `words` with the spaces the reader dropped after punctuation put back: after a comma, a semicolon, a colon, a question
/// or an exclamation mark before a letter, and after a full stop before a capital. Numbers (1,000, 3.5, 20:37), web
/// addresses and file names (memory.sqlite) keep theirs as written.
fn spaced(words: &str) -> String {
    let letters: Vec<char> = words.chars().collect();
    let mut out = String::with_capacity(words.len() + 8);
    for (i, &letter) in letters.iter().enumerate() {
        out.push(letter);
        let (Some(&before), Some(&next)) = (i.checked_sub(1).and_then(|at| letters.get(at)), letters.get(i + 1)) else { continue };
        let after_a_word = before.is_alphabetic() || before == ')' || before == '"';
        let missing = match letter {
            ',' | ';' | ':' | '?' | '!' => next.is_alphabetic(),
            '.' => next.is_uppercase() && !before.is_uppercase(),
            _ => false,
        };
        if missing && after_a_word {
            out.push(' ');
        }
    }
    out
}

/// The order `places` (level, from the page's top left) are read in: columns left to right between the lines that cross
/// them, each column top to bottom, and the places on one line left to right.
fn reading_order(places: &[Place]) -> Vec<usize> {
    let height = middle_height(places);
    let walls = walls(places, height);
    let column = |place: &Place| walls.iter().filter(|&&wall| (place.left + place.right) / 2.0 > wall).count();
    let crosses = |place: &Place| walls.iter().any(|&wall| place.left < wall - height && place.right > wall + height);
    let (crossing, inside): (Vec<usize>, Vec<usize>) = (0..places.len()).partition(|&i| crosses(&places[i]));
    let crossing = rows(places, crossing);
    let cuts: Vec<f32> = crossing.iter().map(|row| middle(&places[row[0]])).collect();
    let band = |place: &Place| cuts.iter().filter(|&&cut| middle(place) > cut).count();
    let mut order = Vec::with_capacity(places.len());
    for at in 0..=crossing.len() {
        for wall in 0..=walls.len() {
            let here = inside.iter().copied().filter(|&i| band(&places[i]) == at && column(&places[i]) == wall).collect();
            order.extend(rows(places, here).into_iter().flatten());
        }
        order.extend(crossing.get(at).into_iter().flatten());
    }
    order
}

fn middle(place: &Place) -> f32 {
    (place.top + place.bottom) / 2.0
}

fn middle_height(places: &[Place]) -> f32 {
    let mut heights: Vec<f32> = places.iter().map(|place| place.bottom - place.top).collect();
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 2).copied().unwrap_or(0.0)
}

/// Where the gutters between columns are, across the page: the middle of each stretch at least `height` wide that few
/// long lines cross, with COLUMN_LINES long lines wholly on each side.
fn walls(places: &[Place], height: f32) -> Vec<f32> {
    let long: Vec<&Place> = places.iter().filter(|place| place.right - place.left >= LONG_LINE * (place.bottom - place.top)).collect();
    let (Some(first), Some(last)) =
        (long.iter().map(|place| place.left).reduce(f32::min), long.iter().map(|place| place.right).reduce(f32::max))
    else {
        return Vec::new();
    };
    let allowed = (long.len() / CROSSING).max(CROSSERS);
    let mut walls = Vec::new();
    let mut opened: Option<f32> = None;
    for x in first.floor() as i64..=last.ceil() as i64 {
        let at = x as f32 + 0.5;
        let open = at < last && long.iter().filter(|place| place.left < at && at < place.right).count() <= allowed;
        match (open, opened) {
            (true, None) => opened = Some(at),
            (false, Some(start)) => {
                opened = None;
                let left = long.iter().filter(|place| (place.left + place.right) / 2.0 < start && place.right <= at).count();
                let right = long.iter().filter(|place| (place.left + place.right) / 2.0 > at && place.left >= start).count();
                if at - start >= height && left >= COLUMN_LINES && right >= COLUMN_LINES {
                    walls.push((start + at) / 2.0);
                }
            }
            _ => {}
        }
    }
    walls
}

/// `chosen` of `places` gathered into lines top to bottom, each line's places left to right: a place is on the line above
/// it when they overlap by more than half the lower one's height.
fn rows(places: &[Place], mut chosen: Vec<usize>) -> Vec<Vec<usize>> {
    chosen.sort_by(|&a, &b| places[a].top.total_cmp(&places[b].top));
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for i in chosen {
        match rows.last_mut() {
            Some(row) if same_line(&places[row[0]], &places[i]) => row.push(i),
            _ => rows.push(vec![i]),
        }
    }
    for row in &mut rows {
        row.sort_by(|&a, &b| places[a].left.total_cmp(&places[b].left));
    }
    rows
}

fn same_line(a: &Place, b: &Place) -> bool {
    let overlap = a.bottom.min(b.bottom) - a.top.max(b.top);
    overlap > 0.5 * (a.bottom - a.top).min(b.bottom - b.top)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use serde_json::{Value, json};
    use ukoo_core::library::pdf::{self, Sheet};
    use ukoo_core::library::score::{self, Miss};

    use super::*;
    use crate::memory::library::{self, files};
    use crate::record;

    #[test]
    fn a_space_dropped_after_punctuation_is_put_back() {
        assert_eq!(spaced("conversations,facts,kept"), "conversations, facts, kept");
        assert_eq!(spaced("through cost:the ends.Then on;so"), "through cost: the ends. Then on; so");
        assert_eq!(spaced("why?because"), "why? because");
        assert_eq!(spaced("1,000 people at 20:37 paid 3.5 each"), "1,000 people at 20:37 paid 3.5 each");
        assert_eq!(
            spaced("see file:///users/a and memory.sqlite or U.S. law, e.g. this"),
            "see file:///users/a and memory.sqlite or U.S. law, e.g. this"
        );
        assert_eq!(spaced("already spaced, as. It should"), "already spaced, as. It should");
    }

    #[test]
    fn the_readers_characters_have_the_blank_first_and_a_space_last() {
        assert_eq!(characters("a\nb\n \n"), ['\0', 'a', 'b', ' ', ' ']);
    }

    #[test]
    fn ctc_keeps_each_run_of_a_character_once_and_drops_the_blanks() {
        let characters = ['\0', 'a', 'b', ' '];
        let step = |best: usize, chance: f32| {
            let mut step = [(1.0 - chance) / 3.0; 4];
            step[best] = chance;
            step
        };
        let steps = [step(1, 0.9), step(1, 0.8), step(0, 0.9), step(1, 0.7), step(2, 0.6), step(2, 0.5), step(3, 0.9), step(1, 0.8)];
        let (words, sure) = decode(&steps.concat(), &characters);
        assert_eq!(words, "aab a");
        assert!((sure - (0.9 + 0.7 + 0.6 + 0.9 + 0.8) / 5.0).abs() < 1e-6);
        assert_eq!(decode(&[step(0, 0.9), step(0, 0.8)].concat(), &characters), (String::new(), 0.0));
    }

    #[test]
    fn regions_are_the_patches_the_finder_marks_as_text() {
        #[rustfmt::skip]
        let map = [
            0.9, 0.9, 0.0, 0.3, 0.0, 0.7,
            0.0, 0.8, 0.0, 0.0, 0.6, 0.0,
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ];
        let regions = regions(&map, 6);
        // A chance of exactly TEXT isn't text, and patches touching only at a corner are two.
        assert_eq!(regions.iter().map(|region| region.pixels.len()).collect::<Vec<_>>(), [3, 1, 1]);
        assert!((regions[0].chance - (0.9 + 0.9 + 0.8) / 3.0).abs() < 1e-6);
        assert!(regions[0].pixels.contains(&(1.5, 1.5)));
    }

    /// A finder's map `width` wide and `height` high, sure of text inside each of `lines`, turned by `turn`.
    fn map(width: usize, height: usize, lines: &[Found], turn: f32) -> Vec<f32> {
        let (sin, cos) = turn.sin_cos();
        (0..width * height)
            .map(|i| {
                let (x, y) = ((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
                let inside = lines.iter().any(|line| {
                    let (dx, dy) = (x - line.x, y - line.y);
                    (dx * cos + dy * sin).abs() <= line.length / 2.0 && (dy * cos - dx * sin).abs() <= line.height / 2.0
                });
                if inside { 0.9 } else { 0.05 }
            })
            .collect()
    }

    fn line(x: f32, y: f32, length: f32, height: f32) -> Found {
        Found { x, y, length, height }
    }

    #[test]
    fn a_pages_turn_is_read_off_its_long_lines() {
        let turn = 0.6f32.to_radians();
        let lines = [line(200.0, 40.0, 300.0, 8.0), line(190.0, 80.0, 280.0, 8.0), line(200.0, 120.0, 300.0, 8.0)];
        let mut map = map(400, 160, &lines, turn);
        // A page number standing upright says nothing of the turn.
        for y in 140..154 {
            for x in 380..386 {
                map[y * 400 + x] = 0.9;
            }
        }
        let regions = regions(&map, 400);
        assert_eq!(regions.len(), 4);
        assert!((super::turn(&regions) - turn).abs() < 0.05f32.to_radians(), "{}", super::turn(&regions).to_degrees());
        // Boxed level, the first line's box would be 27 pixels high.
        let found = found(&regions, super::turn(&regions));
        let (length, height) = grown(300.0, 8.0);
        assert!((found[0].length - length).abs() < 3.0 && (found[0].height - height).abs() < 3.0, "{:?}", found[0]);
        assert_eq!(super::turn(&regions[3..]), 0.0);
    }

    #[test]
    fn a_found_line_is_its_regions_box_grown_as_paddleocr_grows_it() {
        let (length, height) = grown(100.0, 10.0);
        assert!((length - (100.0 + 1500.0 / 110.0)).abs() < 1e-4 && (height - (10.0 + 1500.0 / 110.0)).abs() < 1e-4);
        let found = found(&regions(&map(200, 50, &[line(100.0, 25.0, 100.0, 10.0)], 0.0), 200), 0.0);
        assert_eq!(found.len(), 1);
        assert!((found[0].x - 100.0).abs() < 1e-3 && (found[0].y - 25.0).abs() < 1e-3);
        assert!((found[0].length - length).abs() < 1e-3 && (found[0].height - height).abs() < 1e-3);
        // A faint patch, and one too thin to hold letters, aren't lines.
        let faint: Vec<f32> = map(200, 50, &[line(100.0, 25.0, 100.0, 10.0)], 0.0).iter().map(|chance| chance * 0.5).collect();
        assert!(super::found(&regions(&faint, 200), 0.0).is_empty());
        assert!(super::found(&regions(&map(200, 50, &[line(100.0, 25.0, 100.0, 2.0)], 0.0), 200), 0.0).is_empty());
    }

    #[test]
    fn the_finder_sees_a_page_neither_too_big_nor_too_small() {
        assert_eq!(finder_scale(1700.0, 2200.0), 1.0);
        assert_eq!(finder_scale(3600.0, 4800.0), 0.5);
        assert_eq!(finder_scale(368.0, 500.0), 2.0);
        // A long thin strip isn't scaled past LONGEST to make its short side bigger.
        assert_eq!(finder_scale(200.0, 2400.0), 1.0);
    }

    fn place(left: f32, top: f32, right: f32, bottom: f32) -> Place {
        Place { left, right, top, bottom }
    }

    #[test]
    fn columns_are_read_one_after_the_other_between_the_lines_across_them() {
        let mut places = vec![place(0.0, 0.0, 600.0, 20.0)];
        for row in 0..6 {
            let top = 40.0 + 16.0 * row as f32;
            places.push(place(0.0, top, 280.0, top + 12.0));
            places.push(place(320.0, top + 3.0, 600.0, top + 15.0));
        }
        places.push(place(0.0, 160.0, 600.0, 172.0));
        places.push(place(0.0, 190.0, 280.0, 202.0));
        places.push(place(320.0, 190.0, 600.0, 202.0));
        places.push(place(570.0, 300.0, 590.0, 312.0));
        assert_eq!(reading_order(&places), [0, 1, 3, 5, 7, 9, 11, 2, 4, 6, 8, 10, 12, 13, 14, 15, 16]);
    }

    #[test]
    fn a_single_column_is_read_line_by_line_and_a_lines_pieces_left_to_right() {
        let places =
            [place(300.0, 10.0, 500.0, 24.0), place(0.0, 12.0, 280.0, 24.0), place(0.0, 30.0, 500.0, 42.0), place(0.0, 48.0, 90.0, 60.0)];
        assert_eq!(reading_order(&places), [1, 0, 2, 3]);
        assert!(reading_order(&[]).is_empty());
    }

    #[test]
    fn a_tables_rows_are_read_across() {
        let mut places = vec![place(0.0, 0.0, 600.0, 12.0), place(0.0, 16.0, 600.0, 28.0)];
        for row in 0..4 {
            let top = 50.0 + 30.0 * row as f32;
            for (left, right) in [(10.0, 130.0), (200.0, 240.0), (300.0, 350.0)] {
                places.push(place(left, top, right, top + 12.0));
            }
        }
        places.push(place(0.0, 180.0, 600.0, 192.0));
        assert_eq!(reading_order(&places), (0..places.len()).collect::<Vec<_>>());
    }

    // Pages are drawn this wide: 200 dpi for a letter page, 170 for a slide.
    const DRAWN: u32 = 1700;
    const BAR: f64 = 0.97;
    // How many of a document's misses are shown, longest first.
    const SHOWN: usize = 6;
    // A scan's flaws: turned up to TURNED degrees either way, blurred over BLUR pixels, paper and ink these greys (0 is
    // black), lit unevenly by up to LIGHT across the page, grain this strong.
    const TURNED: f32 = 0.9;
    const BLUR: f32 = 0.8;
    const PAPER: (f32, f32) = (0.78, 0.9);
    const INK: (f32, f32) = (0.1, 0.3);
    const LIGHT: f32 = 0.05;
    const GRAIN: f32 = 0.04;

    /// [UKOO_LIBRARY_MADE=<folder>] cargo test --release -- --ignored reads_scans --nocapture: the PDFs that
    /// `learn/library_pages.py` makes, each page drawn at 200 dpi, made to look scanned (turned under 1°, blurred, on
    /// grey paper lit unevenly, with faded ink and grain) and read by `lines`; every line's words, in order, set against
    /// the words the document holds, and the clean pages' too. Running heads and page numbers read are added words, and
    /// how many of the wrong words they make is shown. The bar is 97% right over the scans. Results in evals/results.
    #[test]
    #[ignore]
    fn reads_scans() {
        let made =
            std::env::var("UKOO_LIBRARY_MADE").map(PathBuf::from).unwrap_or_else(|_| crate::memory_folder().join("evals/library/made"));
        let mut kept: Vec<PathBuf> = std::fs::read_dir(&made)
            .unwrap_or_else(|_| panic!("no {}: the Library's test pages aren't on this computer", made.display()))
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
            .collect();
        kept.sort();
        assert!(!kept.is_empty(), "no documents in {}", made.display());
        let (mut scans, mut cleans, mut pages, mut seconds) = (Tally::default(), Tally::default(), 0, 0.0);
        let mut documents = Vec::new();
        for path in kept {
            let truth: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let had: Vec<String> = truth["paragraphs"].as_array().unwrap().iter().flat_map(|p| score::words(p.as_str().unwrap())).collect();
            let file = made.join(truth["file"].as_str().unwrap());
            let count = files::pages(&file).unwrap().len();
            let (mut scanned_pages, mut clean_pages, mut took) = (Vec::new(), Vec::new(), 0.0);
            for page in 0..count {
                let clean = files::picture(&file, page, DRAWN).unwrap();
                let scan = scanned(&clean, seed(&file, page));
                let started = Instant::now();
                scanned_pages.push(Read::of(&scan));
                took += started.elapsed().as_secs_f64();
                clean_pages.push(Read::of(&clean));
            }
            let (scanned, clean) = (Tally::of(&had, &scanned_pages), Tally::of(&had, &clean_pages));
            let layout = truth["layout"].as_str().unwrap_or_default().to_string();
            println!(
                "{layout:<8} {count:>2} pages {:>5} words  scanned {:>4} wrong {:>5.1}% right, {:>3} more with running heads kept  clean {:>4} wrong {:>5.1}%  {:.2} s a page",
                scanned.words,
                scanned.wrong,
                100.0 * scanned.right(),
                scanned.running,
                clean.wrong,
                100.0 * clean.right(),
                took / count as f64
            );
            for (which, tally) in [("scanned", &scanned), ("clean", &clean)] {
                let mut misses = tally.misses.clone();
                misses.sort_by_key(|miss| std::cmp::Reverse(miss.had.split(' ').count().max(miss.read.split(' ').count())));
                for miss in misses.iter().take(SHOWN) {
                    println!("    {which}: had “{}”  read “{}”", cut(&miss.had), cut(&miss.read));
                }
            }
            documents.push(json!({
                "layout": layout, "pages": count, "words": scanned.words, "wrong": scanned.wrong, "running": scanned.running,
                "clean_wrong": clean.wrong, "clean_running": clean.running, "seconds_a_page": took / count as f64,
            }));
            scans.add(&scanned);
            cleans.add(&clean);
            pages += count;
            seconds += took;
        }
        let met = if scans.right() >= BAR { "met" } else { "missed" };
        println!(
            "all      {pages:>2} pages {:>5} words  scanned {:>4} wrong {:>5.2}% right, {:>3} more with running heads kept  clean {:>4} wrong {:>5.2}%  {:.2} s a page: the bar of {:.0}% {met}",
            scans.words,
            scans.wrong,
            100.0 * scans.right(),
            scans.running,
            cleans.wrong,
            100.0 * cleans.right(),
            seconds / pages as f64,
            100.0 * BAR
        );
        let results = json!({
            "eval": "reads_scans",
            "commit": record::commit(),
            "pages": pages,
            "words": scans.words,
            "wrong": scans.wrong,
            "running": scans.running,
            "clean_wrong": cleans.wrong,
            "clean_running": cleans.running,
            "seconds_a_page": seconds / pages as f64,
            "documents": documents,
        });
        let saved = record::save("reads_scans", &serde_json::to_string_pretty(&results).unwrap());
        if let Some(before) = saved.before.and_then(|before| serde_json::from_str::<Value>(&before).ok()) {
            println!("accepted: {} wrong of {} words", before["wrong"], before["words"]);
        }
        println!("saved {}", saved.file.display());
    }

    fn cut(words: &str) -> String {
        ukoo_core::text::cut(words, 80)
    }

    /// A page's lines as read, with its picture's size.
    struct Read {
        lines: Vec<ScanLine>,
        width: f32,
        height: f32,
    }

    impl Read {
        fn of(picture: &Picture) -> Read {
            Read { lines: lines(picture).unwrap(), width: picture.width as f32, height: picture.height as f32 }
        }
    }

    /// How a document's pages read against its own words.
    #[derive(Default)]
    struct Tally {
        words: usize,
        wrong: usize,
        running: usize,
        misses: Vec<Miss>,
    }

    impl Tally {
        /// Every page's lines in order against `had`; `running` is how many fewer are wrong without the lines the
        /// Library's PDF reader leaves out as running heads and page numbers.
        /// Every page's words as the Library keeps them, cut into parts with the document's running heads left out,
        /// against `had`; `running` is how many more would be wrong with the running heads kept.
        fn of(had: &[String], pages: &[Read]) -> Tally {
            let sheets: Vec<Sheet> = pages.iter().map(|page| library::scan_sheet(&page.lines, page.width, page.height)).collect();
            let (running, body) = (pdf::running(&sheets), pdf::body_size(&sheets));
            let words = |running: &[String]| -> Vec<String> {
                pages
                    .iter()
                    .zip(&sheets)
                    .flat_map(|(page, sheet)| library::scan_parts(&page.lines, sheet, body, running))
                    .flat_map(|part| score::words(&part.words))
                    .collect()
            };
            let kept = score::compare(had, &words(&running));
            let all = score::compare(had, &words(&[]));
            Tally { words: kept.words, wrong: kept.wrong, running: all.wrong.saturating_sub(kept.wrong), misses: kept.misses }
        }

        fn add(&mut self, other: &Tally) {
            self.words += other.words;
            self.wrong += other.wrong;
            self.running += other.running;
        }

        fn right(&self) -> f64 {
            1.0 - self.wrong as f64 / self.words.max(1) as f64
        }
    }

    /// A page's own dice: FNV-1a of its file's name, then its number.
    fn seed(file: &Path, page: usize) -> u64 {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        name.bytes()
            .chain((page as u64).to_le_bytes())
            .fold(0xcbf29ce484222325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x100000001b3))
    }

    /// SplitMix64, so a page's flaws are the same on every run.
    struct Dice(u64);

    impl Dice {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
            z ^ (z >> 31)
        }

        /// Evenly between `low` and `high`.
        fn between(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * (self.next() >> 40) as f32 / (1u64 << 24) as f32
        }

        /// Spread normally around 0 with a spread of 1, by Box and Muller's way.
        fn normal(&mut self) -> f32 {
            let (a, b) = (self.between(f32::EPSILON, 1.0), self.between(0.0, 1.0));
            (-2.0 * a.ln()).sqrt() * (std::f32::consts::TAU * b).cos()
        }
    }

    /// `page` as a scanner might give it: turned a little, blurred, on grey paper lit unevenly, with faded ink and grain.
    fn scanned(page: &Picture, seed: u64) -> Picture {
        let mut dice = Dice(seed);
        let (width, height) = (page.width as usize, page.height as usize);
        let grey: Vec<f32> =
            page.rgba.chunks(4).map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0).collect();
        let turn = dice.between(-TURNED, TURNED).to_radians();
        let blurred = blurred(&turned(&grey, width, height, turn), width, BLUR);
        let (paper, ink, light) = (dice.between(PAPER.0, PAPER.1), dice.between(INK.0, INK.1), dice.between(-LIGHT, LIGHT));
        let mut rgba = Vec::with_capacity(page.rgba.len());
        for (i, value) in blurred.into_iter().enumerate() {
            let across = (i % width) as f32 / width as f32 - 0.5;
            let grey = ink + (paper + light * across - ink) * value + GRAIN * dice.normal();
            let byte = (grey.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba.extend([byte, byte, byte, 255]);
        }
        Picture { width: page.width, height: page.height, rgba }
    }

    /// `grey` turned by `turn` radians about its middle, white where nothing was.
    fn turned(grey: &[f32], width: usize, height: usize, turn: f32) -> Vec<f32> {
        let (sin, cos) = turn.sin_cos();
        let (middle_x, middle_y) = (width as f32 / 2.0, height as f32 / 2.0);
        (0..width * height)
            .map(|i| {
                let (x, y) = ((i % width) as f32 + 0.5 - middle_x, (i / width) as f32 + 0.5 - middle_y);
                let (from_x, from_y) = (x * cos + y * sin + middle_x - 0.5, y * cos - x * sin + middle_y - 0.5);
                if from_x < 0.0 || from_y < 0.0 || from_x > (width - 1) as f32 || from_y > (height - 1) as f32 {
                    return 1.0;
                }
                let (left, top) = (from_x as usize, from_y as usize);
                let (right, bottom) = ((left + 1).min(width - 1), (top + 1).min(height - 1));
                let (across, down) = (from_x - left as f32, from_y - top as f32);
                let at = |x: usize, y: usize| grey[y * width + x];
                let upper = at(left, top) + (at(right, top) - at(left, top)) * across;
                let lower = at(left, bottom) + (at(right, bottom) - at(left, bottom)) * across;
                upper + (lower - upper) * down
            })
            .collect()
    }

    /// `grey`, a grid `width` wide, blurred by a Gaussian `spread` pixels wide.
    fn blurred(grey: &[f32], width: usize, spread: f32) -> Vec<f32> {
        let reach = (2.5 * spread).ceil() as usize;
        let weights: Vec<f32> = (0..=2 * reach).map(|k| (-(k as f32 - reach as f32).powi(2) / (2.0 * spread * spread)).exp()).collect();
        let total: f32 = weights.iter().sum();
        let height = grey.len() / width;
        let pass = |source: &[f32], along_rows: bool| -> Vec<f32> {
            (0..source.len())
                .map(|i| {
                    let (x, y) = (i % width, i / width);
                    let mut sum = 0.0;
                    for (k, weight) in weights.iter().enumerate() {
                        let (x, y) = if along_rows {
                            ((x + k).saturating_sub(reach).min(width - 1), y)
                        } else {
                            (x, (y + k).saturating_sub(reach).min(height - 1))
                        };
                        sum += weight * source[y * width + x];
                    }
                    sum / total
                })
                .collect()
        };
        pass(&pass(grey, true), false)
    }
}
