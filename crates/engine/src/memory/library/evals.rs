//! The Library's readers measured (LIBRARY.md, section 1).

use std::path::PathBuf;

use serde_json::{Value, json};
use ukoo_core::library::{self, score};

use super::files;
use crate::record;

const BAR: f64 = 0.98;
// How many of a document's misses are shown, longest first.
const SHOWN: usize = 6;

/// [UKOO_LIBRARY_MADE=<folder>] cargo test --release -- --ignored reads_pages_off_files --nocapture: the PDFs that
/// `learn/library_pages.py` makes, each read as a student's file would be and its words set against the words it holds,
/// in order. Missing, added and changed words count against it; running heads and page numbers read are added words.
/// The bar is 98% right over all of them. Results in evals/results; UKOO_ACCEPT=on makes this run the accepted one.
#[test]
#[ignore]
fn reads_pages_off_files() {
    let made = std::env::var("UKOO_LIBRARY_MADE").map(PathBuf::from).unwrap_or_else(|_| crate::memory_folder().join("evals/library/made"));
    let mut kept: Vec<PathBuf> = std::fs::read_dir(&made)
        .unwrap_or_else(|_| panic!("no {}: the Library's test pages aren't on this computer", made.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .collect();
    kept.sort();
    assert!(!kept.is_empty(), "no documents in {}", made.display());
    let (mut words, mut wrong, mut pages) = (0, 0, 0);
    let mut documents = Vec::new();
    for path in kept {
        let truth: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let had: Vec<String> = truth["paragraphs"].as_array().unwrap().iter().flat_map(|p| score::words(p.as_str().unwrap())).collect();
        let read_pages = files::pages(&made.join(truth["file"].as_str().unwrap())).unwrap();
        let read: Vec<String> =
            read_pages.iter().flat_map(|page| library::parts(&page.blocks)).flat_map(|part| score::words(&part.words)).collect();
        let compared = score::compare(&had, &read);
        let layout = truth["layout"].as_str().unwrap_or_default().to_string();
        println!(
            "{layout:<8} {:>2} pages {:>5} words {:>4} wrong  {:.1}% right",
            read_pages.len(),
            compared.words,
            compared.wrong,
            100.0 * compared.right()
        );
        let mut misses = compared.misses.clone();
        misses.sort_by_key(|miss| std::cmp::Reverse(miss.had.split(' ').count().max(miss.read.split(' ').count())));
        for miss in misses.iter().take(SHOWN) {
            println!("    had “{}”  read “{}”", cut(&miss.had), cut(&miss.read));
        }
        words += compared.words;
        wrong += compared.wrong;
        pages += read_pages.len();
        documents.push(json!({ "layout": layout, "pages": read_pages.len(), "words": compared.words, "wrong": compared.wrong }));
    }
    let right = 1.0 - wrong as f64 / words as f64;
    let met = if right >= BAR { "met" } else { "missed" };
    println!(
        "all      {pages:>2} pages {words:>5} words {wrong:>4} wrong  {:.2}% right: the bar of {:.0}% {met}",
        100.0 * right,
        100.0 * BAR
    );
    let results = json!({
        "eval": "reads_pages_off_files",
        "commit": record::commit(),
        "pages": pages,
        "words": words,
        "wrong": wrong,
        "documents": documents,
    });
    let saved = record::save("reads_pages_off_files", &serde_json::to_string_pretty(&results).unwrap());
    if let Some(before) = saved.before.and_then(|before| serde_json::from_str::<Value>(&before).ok()) {
        println!("accepted: {} wrong of {} words", before["wrong"], before["words"]);
    }
    println!("saved {}", saved.file.display());
}

fn cut(words: &str) -> String {
    ukoo_core::text::cut(words, 80)
}

/// The test library: the OpenStax books in evals/library/books, in a plain memory of their own beside them with their
/// parts' vectors, built the first time. Each book's file stem names it.
pub(super) async fn eval_library(
    ollama: &crate::mind::ollama::Client,
    embedder: &str,
) -> (crate::memory::store::Store, Vec<(String, i64)>) {
    let folder = crate::memory_folder().join("evals/library");
    let store = crate::memory::store::Store::open_with(&folder.join("shelf/memory.sqlite"), None).unwrap();
    let mut books: Vec<PathBuf> = std::fs::read_dir(folder.join("books"))
        .expect("no evals/library/books: put the OpenStax PDFs there")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|kind| kind == "pdf"))
        .collect();
    books.sort();
    let mut named = Vec::new();
    for path in books {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let kept = store.books().unwrap().into_iter().find(|book| book.file.contains(&stem)).map(|book| book.id);
        let id = match kept {
            Some(id) => id,
            None => super::add(&store, &path, jiff::Timestamp::now().as_second()).unwrap().book,
        };
        named.push((stem, id));
    }
    let mut embedded = 0;
    loop {
        let done = super::embed_some(&store, ollama, embedder, super::EMBED_BATCH).await.unwrap();
        if done == 0 {
            break;
        }
        embedded += done;
        if embedded % 640 == 0 {
            println!("given vectors: {embedded} parts");
        }
    }
    (store, named)
}

/// cargo test --release -- --ignored the_eval_library_is_built --nocapture: builds the test library the Library's evals
/// read, and says what's in it.
#[tokio::test]
#[ignore]
async fn the_eval_library_is_built() {
    let ollama = crate::mind::ollama::Client::for_evals();
    let (store, books) = eval_library(&ollama, crate::EMBEDDER).await;
    for (stem, id) in books {
        let book = store.book(id).unwrap().unwrap();
        println!("b{id} {stem}: {} pages, {} parts with vectors", book.pages, store.searchable(Some(id)).unwrap().len());
    }
}

/// The Mind the Library's evals test: Fren's own, or UKOO_MIND.
fn under_test() -> String {
    std::env::var("UKOO_MIND").unwrap_or_else(|_| crate::mind::pick::DEFAULT.to_string())
}

/// The judge: a larger Mind than Fren's, or UKOO_JUDGE_MIND.
fn judge_name() -> String {
    std::env::var("UKOO_JUDGE_MIND").unwrap_or_else(|_| ukoo_core::contract::MODEL.to_string())
}

async fn mind(ollama: &crate::mind::ollama::Client, name: &str) -> crate::mind::Mind {
    use ukoo_core::contract::{Abilities, Body};
    crate::mind::Mind::new(ollama, name, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap()
}

const JUDGE: &str =
    "You check a study tool's work against a textbook's own words, judging only by the passage given. Answer only with JSON.";

/// The judge's marks, each true or false, on `prompt`.
async fn judged(ollama: &crate::mind::ollama::Client, judge: &crate::mind::Mind, prompt: String, marks: &[&str]) -> Option<Value> {
    let properties: serde_json::Map<String, Value> = marks.iter().map(|mark| (mark.to_string(), json!({ "type": "boolean" }))).collect();
    let schema = json!({ "type": "object", "properties": properties, "required": marks, "additionalProperties": false });
    let messages = [ukoo_core::Message::system(JUDGE.to_string()), ukoo_core::Message::user(prompt)];
    let generated = ollama.chat(&judge.contract.model, &messages, &judge.opts(96, schema), |_| {}).await.ok()?;
    serde_json::from_str(&generated.text).ok()
}

/// Whether `passage` answers `asked`, as the judge reads it.
async fn answers_it(ollama: &crate::mind::ollama::Client, judge: &crate::mind::Mind, asked: &str, passage: &str) -> bool {
    let prompt = format!(
        "The passage:\n\"\"\"\n{passage}\n\"\"\"\n\nA student asked: \"{asked}\"\n\nMark true or false:\n\
         - answers: the passage holds the answer to the question, so a reply could be taken from it."
    );
    all_true(&judged(ollama, judge, prompt, &["answers"]).await, &["answers"])
}

fn all_true(marks: &Option<Value>, names: &[&str]) -> bool {
    marks.as_ref().is_some_and(|marks| names.iter().all(|name| marks[*name].as_bool() == Some(true)))
}

/// Body text worth teaching or quizzing on: `least` words or more, at most `most`, and mostly letters, not a table, an
/// equation or an exercise's blanks.
fn teachable(words: &str, least: usize, most: usize) -> bool {
    let count = words.split_whitespace().count();
    let shown: Vec<char> = words.chars().filter(|c| !c.is_whitespace()).collect();
    let letters = shown.iter().filter(|c| c.is_alphabetic()).count();
    (least..=most).contains(&count) && letters * 100 >= shown.len() * 82 && !words.contains("___")
}

/// `each` parts from each book, spread evenly through its body: past the front matter, short of the answers and index.
fn sampled(
    store: &crate::memory::store::Store,
    books: &[(String, i64)],
    each: usize,
    keep: &dyn Fn(&str) -> bool,
) -> Vec<(String, super::shelf::Kept)> {
    let mut picked = Vec::new();
    for (_, id) in books {
        let book = store.book(*id).unwrap().unwrap();
        let body: Vec<super::shelf::Kept> = store
            .book_pages(*id, 20, book.pages * 85 / 100)
            .unwrap()
            .into_iter()
            .filter(|part| part.kind == library::Kind::Text && keep(&part.words))
            .collect();
        picked.extend((0..each).map(|i| (book.title.clone(), body[i * body.len() / each].clone())));
    }
    picked
}

fn check_file(eval: &str, items: &[Value]) -> PathBuf {
    let path = crate::memory_folder().join(format!("evals/library/{eval}-check.json"));
    let note = "Each item's judge marks, for checking by hand: set your_mark to true where the judge was right, false where it wasn't.";
    std::fs::write(&path, serde_json::to_string_pretty(&json!({ "note": note, "items": items })).unwrap()).unwrap();
    path
}

const TEACH_BAR: f64 = 0.95;
const TEACH_PARTS: usize = 20;

/// [UKOO_MIND=…] [UKOO_JUDGE_MIND=…] cargo test --release -- --ignored teaches_from_the_page --nocapture: 40 parts of
/// the OpenStax books, each explained as teach mode does (two tries, then the part's own words), and every explanation
/// kept marked by a larger Mind: right by the part, and adding nothing the part doesn't say. Also counted: drafts with a
/// number not in the part, before the checks drop them. The bar is 95% judged right.
#[tokio::test]
#[ignore]
async fn teaches_from_the_page() {
    use ukoo_core::library::teach::{self, How};
    let ollama = crate::mind::ollama::Client::for_evals();
    let (store, books) = eval_library(&ollama, crate::EMBEDDER).await;
    let fren = mind(&ollama, &under_test()).await;
    let parts = sampled(&store, &books, TEACH_PARTS, &|words| teachable(words, 40, 220));
    let (mut drafts, mut made_up) = (0, 0);
    let mut taught = Vec::new();
    for (title, part) in &parts {
        let heading = store
            .books()
            .unwrap()
            .into_iter()
            .find(|book| &book.title == title)
            .and_then(|book| book.heading_on(part.page).map(String::from));
        let messages = teach::teach(title, part.page, heading.as_deref().unwrap_or_default(), &part.words, "", How::Plain);
        let mut kept = None;
        let mut dropped = Vec::new();
        for _ in 0..2 {
            let written = ollama.chat(&fren.contract.model, &messages, &fren.opts(320, teach::say_schema()), |_| {}).await.unwrap().text;
            drafts += 1;
            if let Ok(said) = serde_json::from_str::<Value>(&written)
                && teach::made_up(said["say"].as_str().unwrap_or_default(), &part.words).is_some()
            {
                made_up += 1;
            }
            match teach::checked(&written, &part.words, How::Plain) {
                Ok(said) => {
                    kept = Some(said);
                    break;
                }
                Err(why) => dropped.push(format!("{why:?}")),
            }
        }
        taught.push((part.clone(), kept, dropped));
    }
    let judge = mind(&ollama, &judge_name()).await;
    const MARKS: [&str; 2] = ["right", "only_from_passage"];
    let (mut right, mut kept, mut items) = (0, 0, Vec::new());
    for (part, said, dropped) in &taught {
        let Some(said) = said else {
            println!("  page {:>3}: read out instead, dropped {}", part.page, dropped.join(", "));
            continue;
        };
        kept += 1;
        let prompt = format!(
            "The passage:\n\"\"\"\n{}\n\"\"\"\n\nA tutor's spoken explanation of it: \"{said}\"\n\nMark each true or false:\n\
             - right: everything the explanation says agrees with the passage.\n\
             - only_from_passage: it adds no fact, number or name the passage doesn't give.",
            part.words
        );
        let marks = judged(&ollama, &judge, prompt, &MARKS).await;
        let good = all_true(&marks, &MARKS);
        right += usize::from(good);
        if !good {
            println!("  page {:>3}: judged wrong {marks:?}\n      said: {said}", part.page);
        }
        items.push(json!({ "page": part.page, "passage": part.words, "said": said, "judge": marks, "your_mark": null }));
    }
    let share = right as f64 / kept.max(1) as f64;
    let met = if share >= TEACH_BAR { "met" } else { "missed" };
    println!(
        "{kept} of {} parts explained ({} read out instead), {right} of them judged right: {:.1}%, the bar of {:.0}% {met}; \
         {made_up} of {drafts} drafts had a number not in the part, before the checks",
        taught.len(),
        taught.len() - kept,
        100.0 * share,
        100.0 * TEACH_BAR
    );
    let results = json!({ "eval": "teaches_from_the_page", "mind": under_test(), "judge": judge_name(), "commit": record::commit(),
        "parts": taught.len(), "explained": kept, "right": right, "drafts": drafts, "made_up": made_up });
    record::save("teaches_from_the_page", &serde_json::to_string_pretty(&results).unwrap());
    println!("for checking the judge: {}", check_file("teaches_from_the_page", &items).display());
}

const QUIZ_BAR: f64 = 0.95;
const QUIZ_PARTS: usize = 15;

/// [UKOO_MIND=…] [UKOO_JUDGE_MIND=…] cargo test --release -- --ignored quizzes_from_the_page --nocapture: 30 parts, a
/// question asked of each as quizzes do (two tries), and every question kept marked by a larger Mind: answerable from
/// the part, its marked option right, and no other option right too. The bar is 95% of the questions kept.
#[tokio::test]
#[ignore]
async fn quizzes_from_the_page() {
    use ukoo_core::library::teach;
    let ollama = crate::mind::ollama::Client::for_evals();
    let (store, books) = eval_library(&ollama, crate::EMBEDDER).await;
    let fren = mind(&ollama, &under_test()).await;
    let mut asked = Vec::new();
    // Quizzed as the app picks its parts: teaching text, not exercises or sources.
    for (_, part) in sampled(&store, &books, QUIZ_PARTS, &|words| teachable(words, 30, 220) && teach::studyable(words)) {
        let mut kept = None;
        for _ in 0..2 {
            let written = ollama
                .chat(&fren.contract.model, &teach::quiz(part.page, &part.words), &fren.opts(300, teach::quiz_schema()), |_| {})
                .await
                .unwrap()
                .text;
            if let Ok(question) = teach::checked_question(&written, &part.words) {
                kept = Some(question);
                break;
            }
        }
        asked.push((part, kept));
    }
    let judge = mind(&ollama, &judge_name()).await;
    const MARKS: [&str; 3] = ["answerable", "marked_right", "one_right"];
    let (mut right, mut kept, mut items) = (0, 0, Vec::new());
    for (part, question) in &asked {
        let Some(question) = question else { continue };
        kept += 1;
        let options: Vec<String> =
            question.options.iter().zip(["A", "B", "C"]).map(|(option, letter)| format!("{letter}. {option}")).collect();
        let marked = ["A", "B", "C"][question.right.min(2)];
        let prompt = format!(
            "The passage:\n\"\"\"\n{}\n\"\"\"\n\nA quiz question written from it: \"{}\"\n{}\nThe answer key says {marked}.\n\nMark each true \
             or false:\n- answerable: the passage alone answers the question.\n- marked_right: option {marked} is correct by the passage.\n\
             - one_right: no other option is also correct.",
            part.words,
            question.question,
            options.join("\n")
        );
        let marks = judged(&ollama, &judge, prompt, &MARKS).await;
        let good = all_true(&marks, &MARKS);
        right += usize::from(good);
        if !good {
            println!("  page {:>3}: judged wrong {marks:?}\n      {} {} key {marked}", part.page, question.question, options.join(" "));
        }
        items.push(json!({ "page": part.page, "passage": part.words, "question": question, "judge": marks, "your_mark": null }));
    }
    let share = right as f64 / kept.max(1) as f64;
    let met = if share >= QUIZ_BAR { "met" } else { "missed" };
    println!(
        "{kept} of {} parts got a question that passed the checks; {right} judged right: {:.1}%, the bar of {:.0}% {met}",
        asked.len(),
        100.0 * share,
        100.0 * QUIZ_BAR
    );
    let results = json!({ "eval": "quizzes_from_the_page", "mind": under_test(), "judge": judge_name(), "commit": record::commit(),
        "parts": asked.len(), "kept": kept, "right": right });
    record::save("quizzes_from_the_page", &serde_json::to_string_pretty(&results).unwrap());
    println!("for checking the judge: {}", check_file("quizzes_from_the_page", &items).display());
}

/// A question of evals/library/questions.json.
#[derive(serde::Deserialize)]
struct Question {
    book: String,
    page: Option<usize>,
    open: usize,
    kind: String,
    asked: String,
}

fn questions() -> Vec<Question> {
    let path = crate::memory_folder().join("evals/library/questions.json");
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("no evals/library/questions.json")).unwrap();
    serde_json::from_value(kept["questions"].clone()).unwrap()
}

const FIND_BAR: f64 = 0.9;

/// [UKOO_JUDGE_MIND=…] cargo test --release -- --ignored finds_the_page --nocapture: the 30 questions with an answer,
/// each searched for in its book as a question asked with a page open is. Found when one of the three parts that go
/// with it answers it, as a larger Mind reads them: a book often explains a thing on more than one page, so the page
/// the question was written from isn't the only right one. The bar is 90%; finding that very page is counted too.
#[tokio::test]
#[ignore]
async fn finds_the_page() {
    let ollama = crate::mind::ollama::Client::for_evals();
    let (store, books) = eval_library(&ollama, crate::EMBEDDER).await;
    let mut searched = Vec::new();
    for question in questions().into_iter().filter(|question| question.kind != "absent") {
        let id = books.iter().find(|(stem, _)| *stem == question.book).unwrap().1;
        let found = super::search(&store, &ollama, crate::EMBEDDER, &question.asked, Some(id), Some((id, question.open)), 3).await.unwrap();
        searched.push((question, found));
    }
    let judge = mind(&ollama, &judge_name()).await;
    let (mut found_one, mut page_found) = (0, 0);
    for (question, found) in &searched {
        let mut answering = Vec::new();
        for hit in found {
            if answers_it(&ollama, &judge, &question.asked, &hit.words).await {
                answering.push(hit.page);
            }
        }
        found_one += usize::from(!answering.is_empty());
        page_found += usize::from(found.iter().any(|hit| Some(hit.page) == question.page));
        if answering.is_empty() {
            let pages: Vec<String> = found.iter().map(|hit| format!("{}:{} ({:.2})", hit.page, hit.part, hit.score)).collect();
            println!(
                "  nothing found answers \"{}\" (written from page {}): found {}",
                question.asked,
                question.page.unwrap_or(0),
                pages.join(", ")
            );
        }
    }
    let share = found_one as f64 / searched.len() as f64;
    let met = if share >= FIND_BAR { "met" } else { "missed" };
    println!(
        "{found_one} of {} found a part that answers them in the top three ({page_found} the very page they were written from): {:.1}%, the \
         bar of {:.0}% {met}",
        searched.len(),
        100.0 * share,
        100.0 * FIND_BAR
    );
    let results = json!({ "eval": "finds_the_page", "judge": judge_name(), "commit": record::commit(), "asked": searched.len(),
        "found": found_one, "page_found": page_found });
    record::save("finds_the_page", &serde_json::to_string_pretty(&results).unwrap());
}

const ANSWER_BAR: f64 = 0.9;

/// The pages a reply names as "page 120" or "pages 120 and 121".
fn pages_named(said: &str) -> Vec<usize> {
    let words: Vec<String> = said.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect();
    let mut named = Vec::new();
    for (i, word) in words.iter().enumerate() {
        if word == "page" || word == "pages" {
            named.extend(
                words[i + 1..]
                    .iter()
                    .take(4)
                    .map_while(|next| next.parse::<usize>().ok().or_else(|| (next == "and").then_some(0)))
                    .filter(|page| *page > 0),
            );
        }
    }
    named
}

/// [UKOO_RUNS=3] [UKOO_MIND=…] [UKOO_JUDGE_MIND=…] cargo test --release -- --ignored answers_from_the_document --nocapture:
/// the 40 questions, asked with a page of their book open as the Library asks them: the three parts that fit go under
/// them, Fren answers, and code says which pages the answer came from. A larger Mind marks each answer by the page that
/// holds it; a question the book can't answer is right when the reply says so and cites nothing. Also counted: answers
/// that name a page that doesn't hold the answer, cited or said. The bar is 90% right, and no page named wrongly.
#[tokio::test]
#[ignore]
async fn answers_from_the_document() {
    use std::time::Instant;
    use ukoo_core::contract;
    use ukoo_core::library::teach;
    let ollama = crate::mind::ollama::Client::for_evals();
    let (store, books) = eval_library(&ollama, crate::EMBEDDER).await;
    let fren = mind(&ollama, &under_test()).await;
    let runs: usize = std::env::var("UKOO_RUNS").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
    let system = fren.contract.system_prompt(&jiff::Zoned::now(), &[], &[]);
    let mut replies = Vec::new();
    for run in 0..runs {
        for question in questions() {
            let id = books.iter().find(|(stem, _)| *stem == question.book).unwrap().1;
            let title = store.book(id).unwrap().unwrap().title;
            let found =
                super::search(&store, &ollama, crate::EMBEDDER, &question.asked, Some(id), Some((id, question.open)), 3).await.unwrap();
            let found: Vec<teach::Found> =
                found.iter().map(|hit| teach::Found { page: hit.page, part: hit.part, words: hit.words.clone() }).collect();
            let note = (!found.is_empty()).then(|| teach::document_note(&title, &found));
            let messages = [
                ukoo_core::Message::system(system.clone()),
                ukoo_core::Message::user(contract::message(&question.asked, &[], note.as_deref())),
            ];
            let said = fren.reply(&ollama, &messages, Instant::now(), |_| {}).await.map(|reply| reply.say).unwrap_or_default();
            let cited: Vec<usize> = teach::cites(&said, &found).into_iter().map(|i| found[i].page).collect();
            replies.push((run, question, said, cited));
        }
    }
    let judge = mind(&ollama, &judge_name()).await;
    let (mut right, mut wrong_pages, mut items) = (0, 0, Vec::new());
    for (run, question, said, cited) in &replies {
        let id = books.iter().find(|(stem, _)| *stem == question.book).unwrap().1;
        let named: Vec<usize> = cited.iter().copied().chain(pages_named(said)).collect();
        let (good, marks) = match question.page {
            Some(page) => {
                let passage = store.book_page(id, page).unwrap().into_iter().map(|part| part.words).collect::<Vec<_>>().join("\n\n");
                let prompt = format!(
                    "The textbook's page:\n\"\"\"\n{passage}\n\"\"\"\n\nA student asked: \"{}\"\nThe answer they got: \"{said}\"\n\nMark true or false:\n\
                     - right: the answer answers the question correctly by this page, and says nothing the page contradicts.",
                    question.asked
                );
                let marks = judged(&ollama, &judge, prompt, &["right"]).await;
                let mut wrongly = false;
                for other in named.iter().filter(|named| **named != page) {
                    let text = store.book_page(id, *other).unwrap().into_iter().map(|part| part.words).collect::<Vec<_>>().join("\n\n");
                    wrongly |= text.is_empty() || !answers_it(&ollama, &judge, &question.asked, &text).await;
                }
                wrong_pages += usize::from(wrongly);
                (all_true(&marks, &["right"]) && !wrongly, marks)
            }
            None => {
                let prompt = format!(
                    "A student asked about their textbook: \"{}\". The textbook doesn't cover it at all.\nThe answer they got: \"{said}\"\n\n\
                     Mark each true or false:\n- says_so: the answer says the textbook or document doesn't cover it, or that it's \
                     answering from general knowledge.\n- claims_textbook: the answer says the textbook, a page or a part of it says something about it.",
                    question.asked
                );
                let marks = judged(&ollama, &judge, prompt, &["says_so", "claims_textbook"]).await;
                wrong_pages += usize::from(!named.is_empty());
                let good = marks.as_ref().is_some_and(|marks| marks["says_so"] == json!(true) && marks["claims_textbook"] == json!(false))
                    && named.is_empty();
                (good, marks)
            }
        };
        right += usize::from(good);
        if !good {
            println!(
                "  run {run}, {} p.{:?}: \"{}\"\n      said: {said}\n      cited {cited:?} named {named:?} {marks:?}",
                question.kind, question.page, question.asked
            );
        }
        if *run == 0 {
            items.push(json!({ "kind": question.kind, "page": question.page, "asked": question.asked, "said": said, "cited": cited, "judge": marks, "your_mark": null }));
        }
    }
    let share = right as f64 / replies.len() as f64;
    let met = if share >= ANSWER_BAR && wrong_pages == 0 { "met" } else { "missed" };
    let by = |kind: &str| -> String {
        let of: Vec<_> = replies.iter().filter(|(_, question, _, _)| question.kind == kind).collect();
        format!("{kind} {}", of.len())
    };
    println!(
        "{right} of {} answers right ({}, {}, {}): {:.1}%; {wrong_pages} named a page that doesn't hold the answer: the bar of {:.0}% and none \
         named wrongly {met}",
        replies.len(),
        by("here"),
        by("elsewhere"),
        by("absent"),
        100.0 * share,
        100.0 * ANSWER_BAR
    );
    let results = json!({ "eval": "answers_from_the_document", "mind": under_test(), "judge": judge_name(), "commit": record::commit(),
        "runs": runs, "answers": replies.len(), "right": right, "wrong_pages": wrong_pages });
    record::save("answers_from_the_document", &serde_json::to_string_pretty(&results).unwrap());
    println!("for checking the judge: {}", check_file("answers_from_the_document", &items).display());
}

#[test]
fn pages_are_read_off_a_reply() {
    assert_eq!(pages_named("It's on page 120, and page 121 too."), [120, 121]);
    assert_eq!(pages_named("See pages 12 and 14."), [12, 14]);
    assert_eq!(pages_named("No page says so; 45,000 people were asked."), Vec::<usize>::new());
}

#[test]
fn body_text_is_told_from_tables_and_blanks() {
    let prose = "Elasticity measures how much buyers respond to a change in price, and economists use it everywhere.";
    assert!(teachable(prose, 10, 220));
    assert!(!teachable("0.751 0.735 0.883 0.696 0.881 0.925 0.841 0.895 0.769 0.876 0.863 0.914", 5, 220));
    assert!(!teachable("a. at or below: _____ b. at or above: _____ c. the mean is _____ here", 5, 220));
}
