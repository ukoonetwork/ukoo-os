//! What `ukoo setup` downloads and decides, with no I/O: the manifest (INSTALL.md), what's still to get, what it takes,
//! and whether this Mac can run Fren.

use crate::body::eyes;
use crate::mind::ollama::same;

/// What a download is for, in the order setup gets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Speaking, hearing, the end of a turn, voices apart and the sound of the room.
    Voice,
    /// Learning "Hey Fren" and "stop": Whisper tiny.en.
    Learning,
    /// The Library's PDFs and scanned pages: PDFium and the text recognition models (LIBRARY.md).
    Library,
    /// uv, only when the training tools are missing.
    Python,
    /// The Ollama app, only when the Mac has none.
    Ollama,
    /// ffmpeg for sight's photo, only when the Mac has none.
    Camera,
}

/// A file Fren needs. The address is pinned: a Hugging Face commit, or a release page whose file can be replaced under
/// the same name, which its fingerprint then refuses.
#[derive(Debug)]
pub struct Download {
    pub what: &'static str,
    pub part: Part,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub licence: &'static str,
    /// Where it goes under ~/.ukoo: the file, or the folder an archive unpacks to.
    pub to: &'static str,
    /// For an archive, the files the engine uses from it, under `to`: it's in place when these match.
    pub inside: &'static [(&'static str, &'static str)],
}

impl Download {
    pub fn is_archive(&self) -> bool {
        !self.inside.is_empty()
    }
}

/// Everything setup can download, each checked against the copy Fren runs on the Mac it was built on (14 Nov).
pub const DOWNLOADS: &[Download] = &[
    // Kokoro's files one by one, as sherpa-onnx packs them, without the archive's espeak-ng data (GPL), which nothing reads.
    Download {
        what: "Kokoro v1.0, Fren's voice",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/kokoro-multi-lang-v1_0/resolve/f7b96bb6bef5c5da4d3aa4f4e0498fbbf62dc78b/model.onnx",
        bytes: 325_560_556,
        sha256: "b40f62b166ac8164b0627ef48a0b358eda0985e272fb03ef5252e7206305da11",
        licence: "Apache-2.0",
        to: "models/tts/kokoro-multi-lang-v1_0/model.onnx",
        inside: &[],
    },
    Download {
        what: "Kokoro's voices",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/kokoro-multi-lang-v1_0/resolve/f7b96bb6bef5c5da4d3aa4f4e0498fbbf62dc78b/voices.bin",
        bytes: 28_200_960,
        sha256: "1c5a5b983d3d50d8586d437a51f3faa2da7919ce76a013c081e65671a3447c29",
        licence: "Apache-2.0",
        to: "models/tts/kokoro-multi-lang-v1_0/voices.bin",
        inside: &[],
    },
    Download {
        what: "Kokoro's sounds",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/kokoro-multi-lang-v1_0/resolve/f7b96bb6bef5c5da4d3aa4f4e0498fbbf62dc78b/tokens.txt",
        bytes: 687,
        sha256: "6ebb6bb288f20f3ae8d004d3c2ca27697da27c037d75e81a60e2a6a663f95425",
        licence: "Apache-2.0",
        to: "models/tts/kokoro-multi-lang-v1_0/tokens.txt",
        inside: &[],
    },
    Download {
        what: "Kokoro's English dictionary, misaki's",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/kokoro-multi-lang-v1_0/resolve/f7b96bb6bef5c5da4d3aa4f4e0498fbbf62dc78b/lexicon-us-en.txt",
        bytes: 5_956_885,
        sha256: "7daaab53a181be9885b853a8582bf1838186317e5dadacbcef9c426d6fa0da14",
        licence: "Apache-2.0",
        to: "models/tts/kokoro-multi-lang-v1_0/lexicon-us-en.txt",
        inside: &[],
    },
    Download {
        what: "the guesser for words the dictionary doesn't hold",
        part: Part::Voice,
        url: "https://huggingface.co/PeterReid/graphemes_to_phonemes_en_us/resolve/a5631b285d18d59483c32c0c3379cb9fac924f4b/model.safetensors",
        bytes: 3_011_692,
        sha256: "dc4a02e62d4fcb4bb4097ecf00db89b8e1a12a549a52ab6adfbba220b80a55c5",
        licence: "Apache-2.0",
        to: "models/tts/graphemes-to-phonemes-en-us/model.safetensors",
        inside: &[],
    },
    Download {
        what: "Parakeet TDT 0.6B v2, hearing",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/encoder.int8.onnx",
        bytes: 652_282_309,
        sha256: "92a10bd9c23936ea0566c29f963bc57c2a5df4261b6a8921c39abea66557ca8b",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/encoder.int8.onnx",
        inside: &[],
    },
    Download {
        what: "Parakeet's decoder",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/decoder.int8.onnx",
        bytes: 7_257_753,
        sha256: "4d097bae3bac5c96018d5293ba39f1b657296102b142affda40378f38b020f41",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/decoder.int8.onnx",
        inside: &[],
    },
    Download {
        what: "Parakeet's joiner",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/joiner.int8.onnx",
        bytes: 1_739_080,
        sha256: "77a29f3e5ac7d37074e0af465391b80f314015d5b97f0f90c6c7767f1d56f428",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/joiner.int8.onnx",
        inside: &[],
    },
    Download {
        what: "Parakeet's tokens",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/tokens.txt",
        bytes: 9_384,
        sha256: "ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/tokens.txt",
        inside: &[],
    },
    Download {
        what: "Silero, the voice detector",
        part: Part::Voice,
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
        bytes: 643_854,
        sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
        licence: "MIT",
        to: "models/vad/silero_vad.onnx",
        inside: &[],
    },
    Download {
        what: "TitaNet small, telling voices apart",
        part: Part::Voice,
        url: "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/0743f301363dec56491a490f6d6cbc9d67f9a3bf/nemo_en_titanet_small.onnx",
        bytes: 40_257_283,
        sha256: "ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e",
        licence: "NVIDIA NeMo",
        to: "models/diarization/embedding/nemo_en_titanet_small.onnx",
        inside: &[],
    },
    Download {
        what: "Smart Turn v3.2, the end of a turn",
        part: Part::Voice,
        url: "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/f766f81d3cfdf7737ac64aad813d91bbfd56bf93/smart-turn-v3.2-cpu.onnx",
        bytes: 8_679_182,
        sha256: "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f",
        licence: "BSD-2-Clause",
        to: "models/turn/smart-turn-v3.2-cpu.onnx",
        inside: &[],
    },
    Download {
        what: "CED tiny, the music in the room",
        part: Part::Voice,
        url: "https://huggingface.co/k2-fsa/sherpa-onnx-ced-tiny-audio-tagging-2024-04-19/resolve/efe3a5cfad74e56598d855d055006903adc00e38/model.int8.onnx",
        bytes: 6_133_417,
        sha256: "73aa22e783115f6a4ae169b36089907e07d0fd44795595eddea9c1bfc74cc945",
        licence: "Apache-2.0",
        to: "models/tagging/sherpa-onnx-ced-tiny-audio-tagging-2024-04-19/model.int8.onnx",
        inside: &[],
    },
    Download {
        what: "CED tiny's sound names",
        part: Part::Voice,
        url: "https://huggingface.co/k2-fsa/sherpa-onnx-ced-tiny-audio-tagging-2024-04-19/resolve/efe3a5cfad74e56598d855d055006903adc00e38/class_labels_indices.csv",
        bytes: 14_675,
        sha256: "cdd1049833c4b86127c2773ac0d14a2754b6a6d0d1798002ed5c66e699708429",
        licence: "Apache-2.0",
        to: "models/tagging/sherpa-onnx-ced-tiny-audio-tagging-2024-04-19/class_labels_indices.csv",
        inside: &[],
    },
    PDFIUM,
    Download {
        what: "PaddleOCR PP-OCRv3's line finder, for scanned pages",
        part: Part::Library,
        url: "https://huggingface.co/SWHL/RapidOCR/resolve/1cfba2e90fc938db55889873735088de210cc173/PP-OCRv4/en_PP-OCRv3_det_infer.onnx",
        bytes: 2_423_224,
        sha256: "f139598bc2af4e4b6fe98dec11574e30edfdd91fc94ac1425c18ace3bd5a866b",
        licence: "Apache-2.0",
        to: "models/ocr/en_PP-OCRv3/en_PP-OCRv3_det_infer.onnx",
        inside: &[],
    },
    Download {
        what: "PaddleOCR PP-OCRv3's English line reader",
        part: Part::Library,
        url: "https://huggingface.co/SWHL/RapidOCR/resolve/1cfba2e90fc938db55889873735088de210cc173/PP-OCRv3/en_PP-OCRv3_rec_infer.onnx",
        bytes: 8_967_018,
        sha256: "ef7abd8bd3629ae57ea2c28b425c1bd258a871b93fd2fe7c433946ade9b5d9ea",
        licence: "Apache-2.0",
        to: "models/ocr/en_PP-OCRv3/en_PP-OCRv3_rec_infer.onnx",
        inside: &[],
    },
    Download {
        what: "Whisper tiny.en, which the keyword detector hears with",
        part: Part::Learning,
        url: "https://huggingface.co/openai/whisper-tiny.en/resolve/87c7102498dcde7456f24cfd30239ca606ed9063/model.safetensors",
        bytes: 151_060_136,
        sha256: "db59695928ded6043adaef491a53ef4e12da9611184d77c53baa691a60b958ad",
        licence: "Apache-2.0",
        to: "models/whisper/hf-tiny-en/model.safetensors",
        inside: &[],
    },
    Download {
        what: "Whisper tiny.en's settings",
        part: Part::Learning,
        url: "https://huggingface.co/openai/whisper-tiny.en/resolve/87c7102498dcde7456f24cfd30239ca606ed9063/config.json",
        bytes: 1_937,
        sha256: "b5366317df280f79e6cc366f259f379674f81a8721d458acf2e00680ccb10b1d",
        licence: "Apache-2.0",
        to: "models/whisper/hf-tiny-en/config.json",
        inside: &[],
    },
    UV,
    OLLAMA,
    FFMPEG,
];

// The programs setup fetches for this system: the rest of DOWNLOADS is the same everywhere.
#[cfg(not(windows))]
mod system {
    use super::{Download, Mind, Part};

    pub const PDFIUM: Download = Download {
        what: "PDFium chromium/8125, which reads the Library's PDFs",
        part: Part::Library,
        url: "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-mac-arm64.tgz",
        bytes: 3_540_999,
        sha256: "4939bd935ac83ddc09a3a4f038bc43a19cea1660316a3667f26cb07a070e139d",
        licence: "BSD-3-Clause and Apache-2.0; its build MIT",
        to: "models/pdfium/chromium-8125-mac-arm64",
        inside: &[("lib/libpdfium.dylib", "a45c44645523968525c710462691dd974f4efb1013ce1c249919a0939cfb373a")],
    };
    pub const UV: Download = Download {
        what: "uv 0.13.6, which installs Python and the training packages",
        part: Part::Python,
        url: "https://github.com/astral-sh/uv/releases/download/0.13.6/uv-aarch64-apple-darwin.tar.gz",
        bytes: 14_235_670,
        sha256: "60fbd5c8a1ed681845eea28d9d622fcde03c51e91a43465b64a1e17db1ed3472",
        licence: "MIT or Apache-2.0",
        to: "downloads/uv-aarch64-apple-darwin.tar.gz",
        inside: &[],
    };
    pub const OLLAMA: Download = Download {
        what: "Ollama 0.40.13, which runs the Mind",
        part: Part::Ollama,
        url: "https://github.com/ollama/ollama/releases/download/v0.40.13/Ollama-darwin.zip",
        bytes: 229_773_910,
        sha256: "da3189f87034d224beb0708d77b95180bc03872f6e269d59bd888a216055c58a",
        licence: "MIT",
        to: "downloads/Ollama-darwin.zip",
        inside: &[],
    };
    pub const FFMPEG: Download = Download {
        what: "ffmpeg 9.0.2, for sight's photo",
        part: Part::Camera,
        url: "https://ffmpeg.martin-riedl.de/download/macos/arm64/1789931890_9.0.2/ffmpeg.zip",
        bytes: 28_395_699,
        sha256: "c8ed4c4e6978a03c485edbfe4e0a5dc2380f8a30bba5150531b31b094492d924",
        licence: "GPL-3.0",
        to: "downloads/ffmpeg.zip",
        inside: &[],
    };

    /// UFren in Ollama's MLX format, which runs on Apple's chips.
    pub const UFREN: Mind = Mind {
        name: "ufren:0.1-4b",
        from: "ukoo/ufren:0.1-4b",
        what: "the Mind",
        digest: "9ea2fc1d4ff64fa9a686b5197da6e63ccd6846c8eaa5ed3a3b6abdfc9ceebdd7",
        bytes: 3_376_235_398,
        licence: "Apache-2.0",
    };

    /// uv's own archive holds the program in this folder.
    pub const UV_IN_ARCHIVE: &str = "uv-aarch64-apple-darwin/uv";
    /// And ffmpeg's, the program.
    pub const FFMPEG_IN_ARCHIVE: &str = "ffmpeg";
}

#[cfg(windows)]
mod system {
    use super::{Download, Mind, Part};

    pub const PDFIUM: Download = Download {
        what: "PDFium chromium/8125, which reads the Library's PDFs",
        part: Part::Library,
        url: "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-win-x64.tgz",
        bytes: 3_904_987,
        sha256: "9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b",
        licence: "BSD-3-Clause and Apache-2.0; its build MIT",
        to: "models/pdfium/chromium-8125-win-x64",
        inside: &[("bin/pdfium.dll", "4b0dec92555d69437bef0df37be630181ab3e83a6823ca264ede355a4f2ef994")],
    };
    pub const UV: Download = Download {
        what: "uv 0.13.6, which installs Python and the training packages",
        part: Part::Python,
        url: "https://github.com/astral-sh/uv/releases/download/0.13.6/uv-x86_64-pc-windows-msvc.zip",
        bytes: 15_239_500,
        sha256: "a2a8820d5eea32f08ef467ef3b7f66883a9b076d5737a2fc2fbb5f458d1bb50f",
        licence: "MIT or Apache-2.0",
        to: "downloads/uv-x86_64-pc-windows-msvc.zip",
        inside: &[],
    };
    // The standalone server, which Fren starts itself; Ollama's installer would add its own tray icon and updater.
    pub const OLLAMA: Download = Download {
        what: "Ollama 0.40.16, which runs the Mind",
        part: Part::Ollama,
        url: "https://github.com/ollama/ollama/releases/download/v0.40.16/ollama-windows-amd64.zip",
        bytes: 1_618_244_995,
        sha256: "50fcf5ad54277f2fa5d173ebfc93bcb017adbc0c9ef2314daabc96ca9e6aa64e",
        licence: "MIT",
        to: "downloads/ollama-windows-amd64.zip",
        inside: &[],
    };
    pub const FFMPEG: Download = Download {
        what: "ffmpeg 9.0.2, for sight's photo",
        part: Part::Camera,
        url: "https://github.com/GyanD/codexffmpeg/releases/download/9.0.2/ffmpeg-9.0.2-essentials_build.zip",
        bytes: 114_768_076,
        sha256: "60f467265b1e312373dbcd92200c2618a74850f98d3d078e94296bb3fa2047ba",
        licence: "GPL-3.0",
        to: "downloads/ffmpeg.zip",
        inside: &[],
    };

    /// UFren as GGUF, which Ollama runs on any processor; it passed every choice bar (SMALL-MIND-LORA.md).
    pub const UFREN: Mind = Mind {
        name: "ufren:0.1-4b",
        from: "ukoo/ufren:0.1-4b-q4km",
        what: "the Mind",
        digest: "e74e9afa65687874ddffafc4eef255d9cc521eae7f7a2b97b7efb5a4c5f34b92",
        bytes: 2_497_291_999,
        licence: "Apache-2.0",
    };

    pub const UV_IN_ARCHIVE: &str = "uv.exe";
    pub const FFMPEG_IN_ARCHIVE: &str = "ffmpeg-9.0.2-essentials_build/bin/ffmpeg.exe";
}

use system::{FFMPEG, OLLAMA, PDFIUM, UFREN, UV};
pub use system::{FFMPEG_IN_ARCHIVE, UV_IN_ARCHIVE};
/// The Python the training tools run on, as `learn/requirements.txt` was compiled for.
pub const PYTHON: &str = "3.14.7";
/// What uv fetches beside its own download: Python and the training packages, PyTorch most of it.
pub const PYTHON_TOOLS_BYTES: u64 = 200_000_000;
/// The training tools once installed.
const PYTHON_TOOLS_ON_DISK: u64 = 900_000_000;

/// A model Ollama pulls, with the digest Fren was tested on: `/api/tags` gives it, the fingerprint of its manifest.
#[derive(Debug)]
pub struct Mind {
    /// The name Fren knows it by.
    pub name: &'static str,
    /// What Ollama pulls: the same name for ollama.com's own models, `<account>/<name>` for one published under an
    /// account there, which setup then names `name`.
    pub from: &'static str,
    pub what: &'static str,
    pub digest: &'static str,
    pub bytes: u64,
    pub licence: &'static str,
}

impl Mind {
    /// Where it comes from, as the list shows it: ollama.com, or the account there that published it.
    pub fn host(&self) -> String {
        match self.from.split_once('/') {
            Some((account, _)) => format!("ollama.com/{account}"),
            None => "ollama.com".to_string(),
        }
    }
}

pub const MINDS: &[Mind] = &[
    UFREN,
    Mind {
        name: crate::EMBEDDER,
        from: crate::EMBEDDER,
        what: "memory search",
        digest: "85462619ee721b466c5927d109d4cb765861907d5417b9109caebc4e614679f1",
        bytes: 621_875_917,
        licence: "Gemma terms",
    },
    Mind {
        name: eyes::MODEL,
        from: eyes::MODEL,
        what: "sight",
        digest: "afc393e3572c07db0bc84aa460d928a16c75f3fbb9ca9e0dccc4fbd2dafb573e",
        bytes: 1_930_568_531,
        licence: "Apache-2.0",
    },
];

/// How a download stands on this Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    InPlace,
    /// Not there; `have` bytes of an earlier try wait in its part file.
    Missing {
        have: u64,
    },
    /// There, with another fingerprint: downloaded again.
    Changed,
}

/// How a Mind stands in Ollama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MindFound {
    Missing,
    Tested,
    /// Installed under the name, but not the one Fren was tested on.
    Other(String),
}

/// Whether `name` is installed and is the tested Mind, from Ollama's list of names and digests.
pub fn mind_found(installed: &[(String, String)], mind: &Mind) -> MindFound {
    match installed.iter().find(|(name, _)| same(name, mind.name)) {
        None => MindFound::Missing,
        Some((_, digest)) if digest == mind.digest => MindFound::Tested,
        Some((_, digest)) => MindFound::Other(digest.clone()),
    }
}

/// Whether Ollama has the two Minds Fren can't talk without, the Mind and memory search, whatever their digests.
pub fn can_talk(installed: &[(String, String)]) -> bool {
    [UFREN.name, crate::EMBEDDER].iter().all(|needed| installed.iter().any(|(name, _)| same(name, needed)))
}

/// What to do with a part file of `have` bytes, for a file of `bytes`.
#[derive(Debug, PartialEq, Eq)]
pub enum Resume {
    /// Ask the server for the rest, from this byte on.
    From(u64),
    /// It's all there: check its fingerprint.
    Check,
    /// It's longer than the file can be: throw it away.
    Restart,
}

pub fn resume(have: u64, bytes: u64) -> Resume {
    match have.cmp(&bytes) {
        std::cmp::Ordering::Less => Resume::From(have),
        std::cmp::Ordering::Equal => Resume::Check,
        std::cmp::Ordering::Greater => Resume::Restart,
    }
}

/// What setup still has to do, from what it found.
#[derive(Debug, Default)]
pub struct Plan<'a> {
    pub downloads: Vec<&'a Download>,
    /// Bytes of them already in part files.
    pub have: u64,
    /// Minds to pull; when Ollama isn't running yet, all of them, since it can't be asked.
    pub minds: Vec<&'a Mind>,
    pub python: bool,
    pub examples: bool,
}

/// What `found` leaves to do. The Ollama app and ffmpeg come only when the Mac has none, and uv only when the training
/// tools are missing.
pub fn plan<'a>(found: &[(&'a Download, Found)], minds: &[(&'a Mind, MindFound)], have: Have) -> Plan<'a> {
    let wanted = |download: &Download| match download.part {
        Part::Voice | Part::Learning | Part::Library => true,
        Part::Python => !have.python,
        Part::Ollama => !have.ollama,
        Part::Camera => !have.ffmpeg,
    };
    let mut plan = Plan { python: !have.python, examples: !have.examples, ..Plan::default() };
    for &(download, state) in found {
        if state == Found::InPlace || !wanted(download) {
            continue;
        }
        plan.downloads.push(download);
        if let Found::Missing { have } = state {
            plan.have += have;
        }
    }
    plan.minds = minds.iter().filter(|(_, state)| *state != MindFound::Tested).map(|(mind, _)| *mind).collect();
    plan
}

/// What setup found already on the Mac, beside the downloads.
#[derive(Debug, Clone, Copy, Default)]
pub struct Have {
    pub ollama: bool,
    pub ffmpeg: bool,
    /// The training tools run: the venv's Python imports PyTorch and transformers.
    pub python: bool,
    /// Kokoro's examples are all made.
    pub examples: bool,
}

impl Plan<'_> {
    pub fn is_empty(&self) -> bool {
        self.downloads.is_empty() && self.minds.is_empty() && !self.python && !self.examples
    }

    /// Bytes still to download, beside what part files already hold.
    pub fn to_download(&self) -> u64 {
        let files: u64 = self.downloads.iter().map(|d| d.bytes).sum();
        let minds: u64 = self.minds.iter().map(|m| m.bytes).sum();
        files - self.have + minds + if self.python { PYTHON_TOOLS_BYTES } else { 0 }
    }

    /// Disk it takes, with room to spare: an archive and what it unpacks to sit side by side for a moment.
    pub fn disk_needed(&self) -> u64 {
        let archives: u64 = self.downloads.iter().filter(|d| d.is_archive()).map(|d| d.bytes).sum();
        let tools = if self.python { PYTHON_TOOLS_ON_DISK } else { 0 };
        let examples = if self.examples { 100_000_000 } else { 0 };
        self.to_download() + archives + tools + examples + 1_000_000_000
    }

    /// The lines setup shows before asking: what each download is for, its size and where it comes from.
    pub fn listing(&self) -> Vec<String> {
        let mut lines: Vec<String> =
            self.downloads.iter().map(|d| format!("{:>9}  {}, from {} ({})", size(d.bytes), d.what, host(d.url), d.licence)).collect();
        if self.python {
            lines.push(format!(
                "{:>9}  Python {PYTHON} and the training packages, through uv, from pypi.org",
                format!("~{}", size(PYTHON_TOOLS_BYTES))
            ));
        }
        for mind in &self.minds {
            lines.push(format!("{:>9}  {}, {}, from {} ({})", size(mind.bytes), mind.name, mind.what, mind.host(), mind.licence));
        }
        if self.examples {
            lines.push("     made  Kokoro's examples of \"Hey Fren\" and \"stop\", on this Mac: about 9 minutes".to_string());
        }
        lines
    }
}

/// The least memory Fren runs in: Apple's 16 GB, which macOS counts in gigabytes of 2^30 bytes.
#[cfg_attr(windows, allow(dead_code))]
const LEAST_MEMORY: u64 = 16 << 30;

/// Why this Mac can't run Fren, from its chip, macOS version and memory: none when it can.
#[cfg_attr(windows, allow(dead_code))]
pub fn check_mac(arch: &str, macos: &str, memory: u64) -> Vec<String> {
    let mut stops = Vec::new();
    if arch != "aarch64" {
        stops.push("Ukoo OS runs on Macs with Apple chips only.".to_string());
    }
    let major = macos.split('.').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    if major < 14 {
        stops.push(format!("Ukoo OS needs macOS 14 or later; this Mac has {macos}."));
    }
    if memory < LEAST_MEMORY {
        stops.push(format!(
            "Ukoo OS needs 16 GB of memory or more: Fren uses about 7 GB as it talks, and this Mac has {} GB.",
            memory >> 30
        ));
    }
    stops
}

/// The least memory Fren runs in on a PC: 8 GB, of which Windows reports a little less as the graphics take their share.
#[cfg_attr(not(windows), allow(dead_code))]
const LEAST_PC_MEMORY: u64 = 15 << 29;

/// Why this PC can't run Fren, from its processor and memory: none when it can. UFren runs on the processor at 8 GB,
/// slower than on a Mac (SMALL-MIND-LORA.md).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn check_windows(arch: &str, memory: u64) -> Vec<String> {
    let mut stops = Vec::new();
    if arch != "x86_64" {
        stops.push("Ukoo OS runs on 64-bit Intel and AMD PCs for now.".to_string());
    }
    if memory < LEAST_PC_MEMORY {
        stops.push(format!("Ukoo OS needs 8 GB of memory or more: Fren uses about 5 GB as it talks, and this PC has {} GB.", memory >> 30));
    }
    stops
}

/// Bytes in megabytes or gigabytes, the way the lists show them.
pub fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1e9)
    } else if bytes >= 100_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

/// The site a download comes from.
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap_or(rest);
    match rest.split('/').nth(1) {
        Some(owner) if host == "huggingface.co" || host == "github.com" => &rest[..host.len() + 1 + owner.len()],
        _ => host,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(to: &str, part: Part, bytes: u64) -> Download {
        Download { what: "a file", part, url: "https://example.com/a", bytes, sha256: "", licence: "MIT", to: leak(to), inside: &[] }
    }

    fn leak(text: &str) -> &'static str {
        Box::leak(text.to_string().into_boxed_str())
    }

    #[test]
    fn every_download_is_pinned_and_fingerprinted() {
        for d in DOWNLOADS {
            assert_eq!(d.sha256.len(), 64, "{}", d.what);
            assert!(d.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{}", d.what);
            assert!(d.url.starts_with("https://"), "{}", d.what);
            if d.url.contains("huggingface.co") {
                let commit = d.url.split("/resolve/").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or("");
                assert_eq!(commit.len(), 40, "{} isn't pinned to a commit", d.what);
            }
            assert!(d.bytes > 0 && !d.to.starts_with('/') && !d.to.contains(".."), "{}", d.what);
            for (file, sha) in d.inside {
                assert_eq!(sha.len(), 64, "{file}");
            }
        }
        for mind in MINDS {
            assert_eq!(mind.digest.len(), 64, "{}", mind.name);
        }
    }

    #[test]
    fn fren_can_talk_once_the_mind_and_memory_search_are_installed() {
        let pair = |name: &str| (name.to_string(), "abc".to_string());
        assert!(can_talk(&[pair("ufren:0.1-4b"), pair("embeddinggemma:latest"), pair("qwen3:14b")]));
        assert!(!can_talk(&[pair("embeddinggemma:latest")]));
        assert!(!can_talk(&[]));
    }

    #[test]
    fn setup_installs_the_mind_fren_starts_on() {
        assert!(MINDS.iter().any(|mind| same(mind.name, crate::mind::pick::DEFAULT)));
    }

    #[test]
    fn each_file_goes_somewhere_of_its_own() {
        let mut places: Vec<&str> = DOWNLOADS.iter().map(|d| d.to).collect();
        places.sort_unstable();
        places.dedup();
        assert_eq!(places.len(), DOWNLOADS.len());
    }

    #[test]
    fn a_part_file_carries_on_where_it_stopped() {
        assert_eq!(resume(0, 100), Resume::From(0));
        assert_eq!(resume(40, 100), Resume::From(40));
        assert_eq!(resume(100, 100), Resume::Check);
        assert_eq!(resume(140, 100), Resume::Restart);
    }

    #[test]
    fn a_mind_is_checked_by_its_digest() {
        let mind = &MINDS[1];
        assert_eq!(mind_found(&[], mind), MindFound::Missing);
        let tested = [("embeddinggemma:latest".to_string(), mind.digest.to_string())];
        assert_eq!(mind_found(&tested, mind), MindFound::Tested);
        let other = [("embeddinggemma:latest".to_string(), "abc".to_string())];
        assert_eq!(mind_found(&other, mind), MindFound::Other("abc".to_string()));
        assert_eq!(mind_found(&[("embeddinggemma:300m".to_string(), mind.digest.to_string())], mind), MindFound::Missing);
    }

    #[test]
    fn only_what_is_missing_is_planned() {
        let (voice, whisper, uv) =
            (download("models/a", Part::Voice, 100), download("models/w", Part::Learning, 50), download("learn/uv-1", Part::Python, 10));
        let (app, ffmpeg) = (download("downloads/app.zip", Part::Ollama, 200), download("downloads/ff.zip", Part::Camera, 20));
        let found = [
            (&voice, Found::Missing { have: 30 }),
            (&whisper, Found::InPlace),
            (&uv, Found::Missing { have: 0 }),
            (&app, Found::Missing { have: 0 }),
            (&ffmpeg, Found::Changed),
        ];
        let minds = [(&MINDS[0], MindFound::Tested), (&MINDS[1], MindFound::Missing), (&MINDS[2], MindFound::Other("x".to_string()))];

        let all_there = Have { ollama: true, ffmpeg: true, python: true, examples: true };
        let plan = plan(&found, &minds, all_there);
        assert_eq!(plan.downloads.iter().map(|d| d.to).collect::<Vec<_>>(), ["models/a"]);
        assert_eq!(plan.minds.iter().map(|m| m.name).collect::<Vec<_>>(), ["embeddinggemma", eyes::MODEL]);
        assert_eq!(plan.to_download(), 70 + MINDS[1].bytes + MINDS[2].bytes);
        assert!(!plan.python && !plan.examples);

        let nothing = super::plan(&found, &minds, Have::default());
        assert_eq!(
            nothing.downloads.iter().map(|d| d.to).collect::<Vec<_>>(),
            ["models/a", "learn/uv-1", "downloads/app.zip", "downloads/ff.zip"]
        );
        assert!(nothing.python && nothing.examples);
        assert_eq!(nothing.to_download(), 70 + 10 + 200 + 20 + MINDS[1].bytes + MINDS[2].bytes + PYTHON_TOOLS_BYTES);
    }

    #[test]
    fn nothing_to_do_when_everything_is_there() {
        let voice = download("models/a", Part::Voice, 100);
        let plan = plan(
            &[(&voice, Found::InPlace)],
            &[(&MINDS[0], MindFound::Tested)],
            Have { ollama: true, ffmpeg: true, python: true, examples: true },
        );
        assert!(plan.is_empty());
        assert!(plan.listing().is_empty());
    }

    // Windows' Ollama carries NVIDIA's libraries, 1.6 GB against the Mac app's 0.2 GB.
    const MOST_DISK: u64 = if cfg!(windows) { 12_000_000_000 } else { 10_000_000_000 };

    #[test]
    fn a_new_computer_needs_10_gb_free_at_most_or_12_on_windows() {
        let found: Vec<_> = DOWNLOADS.iter().map(|d| (d, Found::Missing { have: 0 })).collect();
        let minds: Vec<_> = MINDS.iter().map(|mind| (mind, MindFound::Missing)).collect();
        let everything = plan(&found, &minds, Have::default());
        assert!(
            everything.disk_needed() <= MOST_DISK,
            "the site asks for {} free, and this needs {}",
            size(MOST_DISK),
            size(everything.disk_needed())
        );
    }

    #[test]
    fn an_archive_needs_room_twice_while_it_unpacks() {
        assert!(PDFIUM.is_archive());
        let plan = Plan { downloads: vec![&PDFIUM], ..Plan::default() };
        assert_eq!(plan.disk_needed(), 2 * PDFIUM.bytes + 1_000_000_000);
    }

    #[test]
    fn no_voice_download_brings_espeak_ng() {
        assert!(DOWNLOADS.iter().all(|download| !download.licence.contains("GPL") || download.part == Part::Camera));
        assert!(
            DOWNLOADS
                .iter()
                .all(|download| !download.url.contains("espeak") && download.inside.iter().all(|(file, _)| !file.contains("espeak")))
        );
    }

    #[test]
    fn the_listing_says_what_where_and_how_big() {
        let parakeet = DOWNLOADS.iter().find(|download| download.what.starts_with("Parakeet TDT")).unwrap();
        let plan = Plan { downloads: vec![parakeet], minds: vec![&MINDS[0]], python: true, examples: true, ..Plan::default() };
        let lines = plan.listing();
        assert_eq!(lines[0], " 652.3 MB  Parakeet TDT 0.6B v2, hearing, from huggingface.co/csukuangfj (CC-BY-4.0)");
        assert!(lines[1].contains("Python 3.14.7") && lines[1].contains("~200.0 MB"), "{}", lines[1]);
        assert_eq!(lines[2], format!("{:>9}  ufren:0.1-4b, the Mind, from ollama.com/ukoo (Apache-2.0)", size(MINDS[0].bytes)));
        assert!(lines[3].contains("about 9 minutes"));
        assert_eq!(MINDS[1].host(), "ollama.com");
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size(9_276_198_565), "9.28 GB");
        assert_eq!(size(349_886_476), "349.9 MB");
        assert_eq!(size(9_384), "10 KB");
        assert_eq!(host("https://huggingface.co/openai/whisper-tiny.en/resolve/x/y"), "huggingface.co/openai");
        assert_eq!(host("https://github.com/k2-fsa/sherpa-onnx/releases/download/a/b"), "github.com/k2-fsa");
        assert_eq!(host("https://ffmpeg.martin-riedl.de/download/macos"), "ffmpeg.martin-riedl.de");
    }

    #[test]
    fn a_mac_without_an_apple_chip_an_old_macos_or_16_gb_stops() {
        assert!(check_windows("x86_64", 8_465_000_000).is_empty(), "an 8 GB laptop with some given to its graphics");
        assert_eq!(check_windows("aarch64", 16 << 30).len(), 1);
        assert_eq!(check_windows("x86_64", 4 << 30).len(), 1);
        assert!(check_mac("aarch64", "26.5", 24 << 30).is_empty());
        assert!(check_mac("aarch64", "15.0", 17_179_869_184).is_empty(), "macOS's count for a 16 GB Mac");
        assert_eq!(check_mac("x86_64", "15.1", 32 << 30).len(), 1);
        assert_eq!(check_mac("aarch64", "13.6.1", 32 << 30), ["Ukoo OS needs macOS 14 or later; this Mac has 13.6.1."]);
        assert_eq!(
            check_mac("aarch64", "15.0", 8 << 30),
            ["Ukoo OS needs 16 GB of memory or more: Fren uses about 7 GB as it talks, and this Mac has 8 GB."]
        );
    }
}
