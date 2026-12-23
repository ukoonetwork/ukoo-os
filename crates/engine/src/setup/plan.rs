//! What `ukoo setup` downloads and decides, with no I/O: the manifest, what's still to get, what it takes, and whether
//! this Mac can run Fren.

use crate::body::eyes;
use crate::mind::wire::Kind;

/// What a download is for, in the order setup gets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Speaking: Kokoro and what turns words into its sounds.
    Voice,
    /// Hearing, the end of a turn, voices apart and the sound of the room.
    Hearing,
    /// The Library's PDFs and scanned pages: PDFium and the text recognition models.
    Library,
    /// llama.cpp's server and the Mind: talking needs both.
    Mind,
    /// Memory search, which talking needs too.
    Memory,
    /// The model that describes the camera's photo, which only sight needs.
    Sight,
    /// ffmpeg for sight's photo, only when the Mac has none.
    Camera,
}

impl Part {
    /// What talking needs, which a first run gets, in the order Fren wakes up with them.
    pub const TALKING: [Part; 4] = [Part::Voice, Part::Hearing, Part::Mind, Part::Memory];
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

/// Everything setup can download, each checked against the copy Fren runs on the Mac it was built on.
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
        part: Part::Hearing,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/encoder.int8.onnx",
        bytes: 652_282_309,
        sha256: "92a10bd9c23936ea0566c29f963bc57c2a5df4261b6a8921c39abea66557ca8b",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/encoder.int8.onnx",
        inside: &[],
    },
    Download {
        what: "Parakeet's decoder",
        part: Part::Hearing,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/decoder.int8.onnx",
        bytes: 7_257_753,
        sha256: "4d097bae3bac5c96018d5293ba39f1b657296102b142affda40378f38b020f41",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/decoder.int8.onnx",
        inside: &[],
    },
    Download {
        what: "Parakeet's joiner",
        part: Part::Hearing,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/joiner.int8.onnx",
        bytes: 1_739_080,
        sha256: "77a29f3e5ac7d37074e0af465391b80f314015d5b97f0f90c6c7767f1d56f428",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/joiner.int8.onnx",
        inside: &[],
    },
    Download {
        what: "Parakeet's tokens",
        part: Part::Hearing,
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/84b478d541cdbf0c296a7ab5f1e20a6f8f998114/tokens.txt",
        bytes: 9_384,
        sha256: "ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d",
        licence: "CC-BY-4.0",
        to: "models/parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/tokens.txt",
        inside: &[],
    },
    Download {
        what: "Silero, the voice detector",
        part: Part::Hearing,
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
        bytes: 643_854,
        sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
        licence: "MIT",
        to: "models/vad/silero_vad.onnx",
        inside: &[],
    },
    Download {
        what: "TitaNet small, telling voices apart",
        part: Part::Hearing,
        url: "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/0743f301363dec56491a490f6d6cbc9d67f9a3bf/nemo_en_titanet_small.onnx",
        bytes: 40_257_283,
        sha256: "ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e",
        licence: "Apache-2.0 (NVIDIA NeMo's)",
        to: "models/diarization/embedding/nemo_en_titanet_small.onnx",
        inside: &[],
    },
    Download {
        what: "Smart Turn v3.2, the end of a turn",
        part: Part::Hearing,
        url: "https://huggingface.co/pipecat-ai/smart-turn-v3/resolve/f766f81d3cfdf7737ac64aad813d91bbfd56bf93/smart-turn-v3.2-cpu.onnx",
        bytes: 8_679_182,
        sha256: "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f",
        licence: "BSD-2-Clause",
        to: "models/turn/smart-turn-v3.2-cpu.onnx",
        inside: &[],
    },
    Download {
        what: "CED tiny, the music in the room",
        part: Part::Hearing,
        url: "https://huggingface.co/k2-fsa/sherpa-onnx-ced-tiny-audio-tagging-2024-04-19/resolve/efe3a5cfad74e56598d855d055006903adc00e38/model.int8.onnx",
        bytes: 6_133_417,
        sha256: "73aa22e783115f6a4ae169b36089907e07d0fd44795595eddea9c1bfc74cc945",
        licence: "Apache-2.0",
        to: "models/tagging/sherpa-onnx-ced-tiny-audio-tagging-2024-04-19/model.int8.onnx",
        inside: &[],
    },
    Download {
        what: "CED tiny's sound names",
        part: Part::Hearing,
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
    LLAMA,
    UFREN,
    EMBEDDINGGEMMA,
    EYES,
    EYES_PROJECTOR,
    FFMPEG,
];

// The programs setup fetches for this system: the rest of DOWNLOADS is the same everywhere.
#[cfg(target_os = "macos")]
mod system {
    use super::{Download, Part};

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
    // llama.cpp's own build for Apple chips, with Metal; its server and the libraries it loads are checked.
    pub const LLAMA: Download = Download {
        what: "llama.cpp b12887, which runs the Minds",
        part: Part::Mind,
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12887/llama-b12887-bin-macos-arm64.tar.gz",
        bytes: 16_978_103,
        sha256: "d850c2c7d0a38ff672b1f205e9ad00d1ce8988a20096f712afeccd7ee32b0d8a",
        licence: "MIT",
        to: crate::mind::server::FOLDER,
        inside: &[
            ("llama-server", "efc5ce8b125ba4aecb4e18381a916fd4ccbac944ec45319403a0c5f7d77605e2"),
            ("libllama-server-impl.dylib", "94d77ca124a0b3ce80f43691a6c458ae941484033b28ca9d2188ee5a97f9de1e"),
            ("libllama-common.1.dylib", "35ada31c98d4f7b5873ce210639611ae5f8ce5f215f67b25264aaae016e3df08"),
            ("libmtmd.1.dylib", "3cc51ba004df2ba67e7f44f333496a3c714f4c3bfb5e0d93107b6602536c076c"),
            ("libllama.1.dylib", "88e527adbcbb37c12409743e55dd64351561e178ca3076686814722120db5b2a"),
            ("libggml.1.dylib", "6d0644931b7dab1c316b13a204544aceaf4f819905bbf3ddf3309134c1673af5"),
            ("libggml-cpu.1.dylib", "572f294f90db1d54e7d3f48420244de3b0dbd705ff4bdaa0d5b1e9bf41f2ed0a"),
            ("libggml-blas.1.dylib", "c6c1e0ce695ba9f5332b2927fc98ef468677e5dcb2e4972748df3b1bb051cb93"),
            ("libggml-metal.1.dylib", "9a97666950f7e48200f3b555841d3ad27f25f05ba362fc25403460d68af4f0e2"),
            ("libggml-rpc.1.dylib", "7870e6c3f8a71c7ee753c95ff07a5dc818423a4a06c778e6016aab55c84a9922"),
            ("libggml-base.1.dylib", "4257da42c4742c32691c61575fc68e752ecf95661d0e9175b28db2c05fcd49e4"),
        ],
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

    /// And ffmpeg's, the program.
    pub const FFMPEG_IN_ARCHIVE: &str = "ffmpeg";
}

#[cfg(windows)]
mod system {
    use super::{Download, Part};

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
    // llama.cpp's Vulkan build: NVIDIA, AMD and Intel graphics, or the processor without them. Its server and the
    // libraries it loads are checked; the processor's other builds load by what the PC has.
    pub const LLAMA: Download = Download {
        what: "llama.cpp b12887, which runs the Minds",
        part: Part::Mind,
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12887/llama-b12887-bin-win-vulkan-x64.zip",
        bytes: 40_125_428,
        sha256: "5dfb1ec69c76bfdc967092fb48f9f6c320ddd04f487f5fa5cc89a272798f246e",
        licence: "MIT",
        to: crate::mind::server::FOLDER,
        inside: &[
            ("llama-server.exe", "8912792337e6932810d912c5b242ca8351ab012e29c4c6669e684aa8b2746aca"),
            ("llama-server-impl.dll", "fba2143c3d51b27cc57017e730b12f9ed07c9cc0cbdd5cba84d2cd99961dbad9"),
            ("llama.dll", "545ecff2b7cd3dd6ace1d4b6407bfcd9c8bad2437fd61cff51af56dbdf4c3845"),
            ("llama-common.dll", "b15bd61c64d7f71e63654ddd8895edbb0691e4c7c085585bc7f58e23fb2ae3a7"),
            ("mtmd.dll", "003cea810d1e3a6173454715cc86b16ef106d2a65967f8083504eda64dd731a4"),
            ("ggml.dll", "b0f3e2ebbfaf21d1ea037c02888f9da18627944b27ca17a8f96f30147cc395c0"),
            ("ggml-base.dll", "9c3d9fcc03e1e9e73463838c9eb1e40fb8e45eb68f9b44a2802def9c2a6f4df6"),
            ("ggml-vulkan.dll", "163f9905577884d3169d925a0529df2e92d3d2fce7e3818ac18e9463691e70ea"),
            ("ggml-rpc.dll", "261d1426a80041e8ef8f9310b42cb76b7c8b59fc36bec5cbc2469c8e0fb2c0c9"),
            ("ggml-cpu-x64.dll", "8a9669ddded60525ce9ffd76bda6a0edd28452c73685bc39ee930406cb3f9e95"),
            ("libomp.dll", "1e4222f195d84e7355109d778e751dfe3c085e42c947f7fe3d7853181329dd40"),
        ],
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

    pub const FFMPEG_IN_ARCHIVE: &str = "ffmpeg-9.0.2-essentials_build/bin/ffmpeg.exe";
}

// On Linux, llama.cpp's Vulkan build on Intel and AMD, as on Windows, and its build for the processor on ARM: a Jetson's
// graphics would need a CUDA build of its own.
#[cfg(target_os = "linux")]
mod system {
    use super::{Download, Part};

    #[cfg(target_arch = "aarch64")]
    pub const PDFIUM: Download = Download {
        what: "PDFium chromium/8125, which reads the Library's PDFs",
        part: Part::Library,
        url: "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-linux-arm64.tgz",
        bytes: 3_728_574,
        sha256: "8b8818f2ec57d1b213d952ca6d7f0ffeca9d0110487d0e20ad83ba918bc92efa",
        licence: "BSD-3-Clause and Apache-2.0; its build MIT",
        to: "models/pdfium/chromium-8125-linux-arm64",
        inside: &[("lib/libpdfium.so", "8cdc437dce84a6493b9ec6c4f5ad9ff2c299e505acfd7b0ad38cb440805b2c70")],
    };
    // Its server, the libraries it loads, and the build for every generation of ARM processor, one of which it loads.
    #[cfg(target_arch = "aarch64")]
    pub const LLAMA: Download = Download {
        what: "llama.cpp b12887, which runs the Minds",
        part: Part::Mind,
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12887/llama-b12887-bin-ubuntu-arm64.tar.gz",
        bytes: 19_148_875,
        sha256: "b5ec57412ee5256654b69cb366a671400f7d275ba6dee26fa0b9bca4588c82fc",
        licence: "MIT",
        to: crate::mind::server::FOLDER,
        inside: &[
            ("llama-server", "0e65bcf97e4acc95fa8c982a8e48d4143cfb09f0692897cf6d39e2f150e98632"),
            ("libllama-server-impl.so", "d884efbe51fa2f90293e4db5d56bd03e78d58e257acf7a65267216387a23035f"),
            ("libllama-common.so.1", "448eea0ba9e0c3619e6eeb5c9f250b3bf5ac664e946c16ceb45eda7f34580ac2"),
            ("libmtmd.so.1", "dfe3b4ca20e724928a57c459e774c513636a6645864bfca3c5c5f201e2340a66"),
            ("libllama.so.1", "b99fa0c279dac82a3a50a8bde3dbf913c1baa1ae21dd1c6c8e0fcd5bb029ca54"),
            ("libggml.so.1", "158aba4b44122a6685e3740a424280c5d6176d4e26610f60716455fc9d9728af"),
            ("libggml-base.so.1", "45dff626842bfdbaee3c1c0cd042e1e0dec060ee74dc91c08ec5bedd4b13af31"),
            ("libggml-rpc.so", "b698091dd558e69ab1173a1d879723e1ab3ad2409e14b4b7fed82949277828ab"),
            ("libggml-cpu-armv8.0_1.so", "2377d578303316d7da0f41b40ba908af912ff294121c9191657c968f615baf2a"),
            ("libggml-cpu-armv8.2_1.so", "387beefd7136584e2119fcf5c0becbed595c2ccef55998a8724d70a396bb5ea8"),
            ("libggml-cpu-armv8.2_2.so", "b750d3f24042e617f7c4bfc8cfdd649e2cfb14e6e81d6eb1e44592dcfeb012c1"),
            ("libggml-cpu-armv8.2_3.so", "300ac44fd15f98c220f0bb515f7ad534fa030ab02fa7b5ffc99b546c5787fa6e"),
            ("libggml-cpu-armv8.6_1.so", "63c12030610e3934240dccc895be2bdd4b11e96073ac3aabca01c79ff733f82e"),
            ("libggml-cpu-armv8.6_2.so", "d35374e4b21fdabd5403a1356e0481c320397e3ff2dfbdefe22b6fe343ee4536"),
            ("libggml-cpu-armv9.2_1.so", "59f169a0c1e2341aee947821e4d1ad4f592171cb042bba3a914699db9024cc27"),
            ("libggml-cpu-armv9.2_2.so", "20a40dd96118f7b21b22f90c48d18dc8d7befecc13635b64cdcf43f33dbe188d"),
        ],
    };
    // From the builder the Mac's comes from.
    #[cfg(target_arch = "aarch64")]
    pub const FFMPEG: Download = Download {
        what: "ffmpeg 9.0.2, for sight's photo",
        part: Part::Camera,
        url: "https://ffmpeg.martin-riedl.de/download/linux/arm64/1789931697_9.0.2/ffmpeg.zip",
        bytes: 28_753_826,
        sha256: "93a76ae90db5474eecdf951a729857c64f3de23567228d6a7d5e6e8e3cd1021b",
        licence: "GPL-3.0",
        to: "downloads/ffmpeg.zip",
        inside: &[],
    };

    #[cfg(target_arch = "x86_64")]
    pub const PDFIUM: Download = Download {
        what: "PDFium chromium/8125, which reads the Library's PDFs",
        part: Part::Library,
        url: "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8125/pdfium-linux-x64.tgz",
        bytes: 3_828_800,
        sha256: "e1c3ce6e270cb5e0c20816b379ad9f2c1309972697c505f508de92bf5e7d6659",
        licence: "BSD-3-Clause and Apache-2.0; its build MIT",
        to: "models/pdfium/chromium-8125-linux-x64",
        inside: &[("lib/libpdfium.so", "1c251efce460d67437a4c76d4be9033ae2f17bf5603f5bff1af10209b94ca723")],
    };
    // Its server and the libraries it loads; the processor's other builds load by what the PC has, as on Windows.
    #[cfg(target_arch = "x86_64")]
    pub const LLAMA: Download = Download {
        what: "llama.cpp b12887, which runs the Minds",
        part: Part::Mind,
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b12887/llama-b12887-bin-ubuntu-vulkan-x64.tar.gz",
        bytes: 38_168_758,
        sha256: "e8016eeb45998af2df5bbc9cbdce58a01593c30f369426b6588c7d6dd20af77b",
        licence: "MIT",
        to: crate::mind::server::FOLDER,
        inside: &[
            ("llama-server", "9d1cbf9214f27255487d1e10c740d50e4701bde0c191613a16508bcfea3ae380"),
            ("libllama-server-impl.so", "026bd3b29f56ff66862b10b82daf7dfa334ed0e387d072fcc989b08401d51277"),
            ("libllama-common.so.1", "06798f183ab667b5d619555b20e70f06b8745a502d84ca43e324f512c20166a8"),
            ("libmtmd.so.1", "fb782147635ca720a62e61e9f2618e550e8c5e2e7e7a24dc9fc1995de4f69234"),
            ("libllama.so.1", "f946ac725cc37205377a0fd8b8103e18bb087be51029a35c80a3ca8e351940aa"),
            ("libggml.so.1", "cfe565e41d23150d9ca766e40f915d1d6e0d8c45bce154ca53a2028dd39c8583"),
            ("libggml-base.so.1", "13465eab350ca965d50d102ee888b7c9c8251f12b87eca14c307d252dc1d6e1b"),
            ("libggml-vulkan.so", "3b41e2767757ec57f144feb3dbe61e1cfaa19a63f6571ff43caab07e1e7a1e5d"),
            ("libggml-rpc.so", "9919c86895645dbb7c31c99b3a8ee147ca9433f4c9210809940459bef9c05681"),
            ("libggml-cpu-x64.so", "228b9676c12d4b32d6a85f50aba7b9fc81ca64f48c58f8a495cbcf28277cd666"),
        ],
    };
    #[cfg(target_arch = "x86_64")]
    pub const FFMPEG: Download = Download {
        what: "ffmpeg 9.0.2, for sight's photo",
        part: Part::Camera,
        url: "https://ffmpeg.martin-riedl.de/download/linux/amd64/1789931100_9.0.2/ffmpeg.zip",
        bytes: 33_326_445,
        sha256: "fa8ecf4abbd290d98f7d188b8649cc6b391ae209a98452be955a15aab1909d7f",
        licence: "GPL-3.0",
        to: "downloads/ffmpeg.zip",
        inside: &[],
    };

    pub const FFMPEG_IN_ARCHIVE: &str = "ffmpeg";
}

pub use system::FFMPEG_IN_ARCHIVE;
use system::{FFMPEG, LLAMA, PDFIUM};

/// UFren 0.3 at Q4_K_M, the file ollama.com serves as `ukoo/ufren:0.3-4b`: trained to read a prompt half the size, it
/// matched UFren 0.2 on everything but rules. As GGUF, llama-server keeps its read-ahead, where Ollama's MLX build lost
/// it under memory pressure.
const UFREN: Download = Download {
    what: "UFren 0.3, the Mind",
    part: Part::Mind,
    url: "https://registry.ollama.ai/v2/ukoo/ufren/blobs/sha256:ce61b13fe2bee48606d1710a68c186875578a02c8e5596d4cb4d8e5f9380840f",
    bytes: 2_497_278_944,
    sha256: "ce61b13fe2bee48606d1710a68c186875578a02c8e5596d4cb4d8e5f9380840f",
    licence: "Apache-2.0",
    to: "models/minds/ufren-0.3-4b.gguf",
    inside: &[],
};

/// UFren 0.3 at 1.7B, the file ollama.com serves as `ukoo/ufren:0.3-1.7b`, for computers under 12 GB.
const UFREN_SMALL: Download = Download {
    what: "UFren 0.3 · 1.7B, the Mind",
    part: Part::Mind,
    url: "https://registry.ollama.ai/v2/ukoo/ufren/blobs/sha256:4cec5f315657af3054965cf2f49b6d6508b05a97221f8d039efe6d15237f47be",
    bytes: 1_107_408_736,
    sha256: "4cec5f315657af3054965cf2f49b6d6508b05a97221f8d039efe6d15237f47be",
    licence: "Apache-2.0",
    to: "models/minds/ufren-0.3-1.7b.gguf",
    inside: &[],
};

/// Below this, the 1.7B: the 4B swaps on an 8 GB computer.
const SMALL_MIND_BELOW: u64 = 12 << 30;

/// The Minds this Ukoo was built with, any of which Settings can download.
pub fn built_in_minds() -> [&'static Download; 2] {
    [&UFREN, &UFREN_SMALL]
}

/// The Mind this Ukoo was built to offer a computer with `memory` bytes, when the signed Minds list can't say
/// (setup/list.rs): the 4B when its memory is unknown.
pub fn built_in_mind(memory: Option<u64>) -> &'static Download {
    match memory {
        Some(memory) if memory < SMALL_MIND_BELOW => &UFREN_SMALL,
        _ => &UFREN,
    }
}

/// Every download, with `mind` as the Mind.
pub fn downloads(mind: &'static Download) -> impl Iterator<Item = &'static Download> {
    DOWNLOADS.iter().map(move |download| if download.to == UFREN.to { mind } else { download })
}

/// EmbeddingGemma as ggml-org converts it: Ollama's own copy is in a layout llama.cpp can't read. Its vectors match the
/// ones memory already holds.
const EMBEDDINGGEMMA: Download = Download {
    what: "EmbeddingGemma 300M, memory search",
    part: Part::Memory,
    url: "https://huggingface.co/ggml-org/embeddinggemma-300M-GGUF/resolve/0f741b5a6585bd53aeb15cd1372c56f2a0f65e12/embeddinggemma-300M-Q8_0.gguf",
    bytes: 333_590_944,
    sha256: "b5ce9d77a3fc4b3b39ccb5643c36777911cc4eb46a66962eadfa3f5f60490d63",
    licence: "Gemma terms",
    to: "models/memory/embeddinggemma-300M-Q8_0.gguf",
    inside: &[],
};

/// Qwen3-VL 2B as ollama.com serves `qwen3-vl:2b-instruct`: the model, and the picture reader beside it.
const EYES: Download = Download {
    what: "Qwen3-VL 2B, sight",
    part: Part::Sight,
    url: "https://registry.ollama.ai/v2/library/qwen3-vl/blobs/sha256:bd2179e37645d5435e0214e5399e5997408a7e9685ba527cbb60726e6a32fd99",
    bytes: 1_108_016_576,
    sha256: "bd2179e37645d5435e0214e5399e5997408a7e9685ba527cbb60726e6a32fd99",
    licence: "Apache-2.0",
    to: "models/sight/qwen3-vl-2b-instruct.gguf",
    inside: &[],
};

const EYES_PROJECTOR: Download = Download {
    what: "Qwen3-VL 2B's picture reader",
    part: Part::Sight,
    url: "https://registry.ollama.ai/v2/library/qwen3-vl/blobs/sha256:4dc7bc5863d7fc3ad784acf677f72f009ab5fd3758855f1996b678b621817190",
    bytes: 822_540_352,
    sha256: "4dc7bc5863d7fc3ad784acf677f72f009ab5fd3758855f1996b678b621817190",
    licence: "Apache-2.0",
    to: "models/sight/qwen3-vl-2b-instruct-projector.gguf",
    inside: &[],
};

/// A model Fren runs, by the name it knows it by, and where setup puts its files under ~/.ukoo.
#[derive(Debug)]
pub struct Mind {
    pub name: &'static str,
    pub kind: Kind,
    pub model: &'static str,
    /// Sight's picture reader, beside its model.
    pub projector: Option<&'static str>,
}

/// Ukoo's own models. Any other Mind is a GGUF in `mind::llama::MINDS_FOLDER`.
pub const MINDS: &[Mind] = &[
    Mind { name: crate::mind::pick::DEFAULT, kind: Kind::Talk, model: UFREN.to, projector: None },
    Mind { name: crate::EMBEDDER, kind: Kind::Embed, model: EMBEDDINGGEMMA.to, projector: None },
    Mind { name: eyes::MODEL, kind: Kind::Sight, model: EYES.to, projector: Some(EYES_PROJECTOR.to) },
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
}

/// What setup gets beyond talking. Each also comes by itself the first time it's used, so a first run gets only what
/// talking needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct With {
    /// ffmpeg and the model that describes the camera's photo.
    pub sight: bool,
    /// PDFium and the scan readers.
    pub library: bool,
}

impl With {
    pub const ALL: With = With { sight: true, library: true };
    pub const SIGHT: With = With { sight: true, library: false };
    pub const LIBRARY: With = With { sight: false, library: true };
}

/// What `found` leaves to do, of talking and what `with` adds. ffmpeg comes only when the computer has none.
pub fn plan<'a>(found: &[(&'a Download, Found)], have: Have, with: With) -> Plan<'a> {
    let wanted = |download: &Download| match download.part {
        Part::Voice | Part::Hearing | Part::Mind | Part::Memory => true,
        Part::Library => with.library,
        Part::Sight => with.sight,
        Part::Camera => with.sight && !have.ffmpeg,
    };
    let mut plan = Plan::default();
    for &(download, state) in found {
        if state == Found::InPlace || !wanted(download) {
            continue;
        }
        plan.downloads.push(download);
        if let Found::Missing { have } = state {
            plan.have += have;
        }
    }
    plan
}

/// What setup found already on the Mac, beside the downloads.
#[derive(Debug, Clone, Copy, Default)]
pub struct Have {
    pub ffmpeg: bool,
}

impl Plan<'_> {
    pub fn is_empty(&self) -> bool {
        self.downloads.is_empty()
    }

    /// Bytes still to download, beside what part files already hold.
    pub fn to_download(&self) -> u64 {
        self.downloads.iter().map(|d| d.bytes).sum::<u64>() - self.have
    }

    /// Disk it takes, with room to spare: an archive and what it unpacks to sit side by side for a moment.
    pub fn disk_needed(&self) -> u64 {
        let archives: u64 = self.downloads.iter().filter(|d| d.is_archive()).map(|d| d.bytes).sum();
        self.to_download() + archives + 1_000_000_000
    }

    /// The lines setup shows before asking: what each download is for, its size and where it comes from.
    pub fn listing(&self) -> Vec<String> {
        // A model's files from one place make one line, as one thing: Parakeet's four, not four things.
        let mut lines: Vec<String> = Vec::new();
        let mut downloads = self.downloads.iter().peekable();
        while let Some(first) = downloads.next() {
            let (mut bytes, mut files) = (first.bytes, 1);
            while let Some(next) = downloads.next_if(|next| folder_of(next.url) == folder_of(first.url)) {
                (bytes, files) = (bytes + next.bytes, files + 1);
            }
            let count = if files > 1 { format!(" ({files} files)") } else { String::new() };
            lines.push(format!("{:>9}  {}{count}, from {} ({})", size(bytes), first.what, host(first.url), first.licence));
        }
        lines
    }
}

/// Where a download sits, without its file's name.
fn folder_of(url: &str) -> &str {
    url.rsplit_once('/').map_or(url, |(folder, _)| folder)
}

/// The least memory Fren runs in on a Mac: Apple's 8 GB, which macOS counts in gigabytes of 2^30 bytes. Under 12 GB it
/// thinks with the 1.7B (`SMALL_MIND_BELOW`) and runs lean, as an 8 GB PC does.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LEAST_MEMORY: u64 = 8 << 30;

/// Why this Mac can't run Fren, from its chip, macOS version and memory: none when it can.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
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
        stops
            .push(format!("Ukoo OS needs 8 GB of memory or more: Fren uses about 5 GB as it talks, and this Mac has {} GB.", memory >> 30));
    }
    stops
}

/// The least memory Fren runs in on a PC: 8 GB, of which Windows reports a little less as the graphics take their share.
#[cfg_attr(not(windows), allow(dead_code))]
const LEAST_PC_MEMORY: u64 = 15 << 29;

/// Why this PC can't run Fren, from its processor and memory: none when it can. UFren runs on the processor at 8 GB,
/// slower than on a Mac.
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

/// The least memory Fren runs in on Linux: 8 GB, of which a Jetson keeps some for itself.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LEAST_LINUX_MEMORY: u64 = 7 << 30;

/// The oldest glibc llama.cpp's Linux builds start on, and a system that has it: the ARM64 build is made on Ubuntu 24.04,
/// the Intel and AMD one on 22.04.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const LEAST_GLIBC: [(&str, (u32, u32), &str); 2] = [
    ("aarch64", (2, 38), "Ubuntu 24.04 on 64-bit ARM, such as JetPack 7.2 or Raspberry Pi OS Trixie"),
    ("x86_64", (2, 34), "Ubuntu 22.04"),
];

/// Why this Linux computer or board can't run Fren, from its processor, memory and glibc (none when it has another C
/// library): none when it can.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn check_linux(arch: &str, memory: u64, glibc: Option<(u32, u32)>) -> Vec<String> {
    let mut stops = Vec::new();
    if !matches!(arch, "aarch64" | "x86_64") {
        stops.push("Ukoo OS runs on 64-bit ARM, Intel and AMD processors.".to_string());
    }
    if memory < LEAST_LINUX_MEMORY {
        stops.push(format!(
            "Ukoo OS needs 8 GB of memory or more: Fren uses about 5 GB as it talks, and this computer has {} GB.",
            memory >> 30
        ));
    }
    if let (Some(have), Some((_, least, system))) = (glibc, LEAST_GLIBC.iter().find(|(name, ..)| *name == arch))
        && have < *least
    {
        stops.push(format!(
            "Ukoo OS needs a system as new as {system}: this one has glibc {}.{}, and the Mind needs {}.{}.",
            have.0, have.1, least.0, least.1
        ));
    }
    stops
}

/// glibc's version from what `getconf GNU_LIBC_VERSION` prints, such as "glibc 2.35".
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn glibc(getconf: &str) -> Option<(u32, u32)> {
    let (major, minor) = getconf.trim().strip_prefix("glibc ")?.split_once('.')?;
    Some((major.parse().ok()?, minor.split('.').next()?.parse().ok()?))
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

/// The site a download comes from, with the account on sites that hold many: ollama.com's own models are its
/// "library".
pub fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or(rest);
    match (host, parts.next(), parts.next()) {
        ("huggingface.co" | "github.com", Some(owner), _) => format!("{host}/{owner}"),
        ("registry.ollama.ai", Some("v2"), Some("library")) => "ollama.com".to_string(),
        ("registry.ollama.ai", Some("v2"), Some(owner)) => format!("ollama.com/{owner}"),
        _ => host.to_string(),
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
        // ollama.com names a file by its fingerprint, so its address pins it.
        for d in DOWNLOADS.iter().chain([&UFREN_SMALL]).filter(|d| d.url.contains("registry.ollama.ai")) {
            assert!(d.url.ends_with(&format!("/blobs/sha256:{}", d.sha256)), "{}", d.what);
        }
    }

    #[test]
    fn a_first_run_gets_only_what_talking_needs() {
        let found: Vec<_> = DOWNLOADS.iter().map(|d| (d, Found::Missing { have: 0 })).collect();
        let talk = plan(&found, Have::default(), With::default());
        assert!(talk.downloads.iter().all(|d| Part::TALKING.contains(&d.part)), "{:?}", talk.listing());
        let sight = plan(&found, Have::default(), With::SIGHT);
        assert_eq!(sight.downloads.iter().filter(|d| matches!(d.part, Part::Sight | Part::Camera)).count(), 3);
        let lines = talk.listing();
        assert!(lines.iter().any(|line| line.contains("Parakeet") && line.contains("(4 files)")), "{lines:?}");
        assert_eq!(lines.len(), 10, "seven for the voice, then llama.cpp, the Mind and memory search: {lines:#?}");
        let library = plan(&found, Have::default(), With::LIBRARY);
        assert_eq!(library.downloads.iter().filter(|d| d.part == Part::Library).count(), 3);
    }

    #[test]
    fn setup_gets_every_file_of_ukoos_own_models() {
        assert_eq!(MINDS[0].name, crate::mind::pick::DEFAULT, "the Mind Fren starts on");
        for mind in MINDS {
            for file in [Some(mind.model), mind.projector].into_iter().flatten() {
                assert!(DOWNLOADS.iter().any(|d| d.to == file), "{} ({file})", mind.name);
            }
        }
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
    fn only_what_is_missing_is_planned() {
        let (voice, scans) = (download("models/a", Part::Voice, 100), download("models/s", Part::Library, 50));
        let (mind, eyes) = (download("models/m", Part::Mind, 200), download("models/e", Part::Sight, 30));
        let ffmpeg = download("downloads/ff.zip", Part::Camera, 20);
        let found = [
            (&voice, Found::Missing { have: 30 }),
            (&scans, Found::InPlace),
            (&mind, Found::Missing { have: 0 }),
            (&eyes, Found::Changed),
            (&ffmpeg, Found::Changed),
        ];
        let plan = plan(&found, Have { ffmpeg: true }, With::ALL);
        assert_eq!(plan.downloads.iter().map(|d| d.to).collect::<Vec<_>>(), ["models/a", "models/m", "models/e"]);
        assert_eq!(plan.to_download(), 70 + 200 + 30);
        let talking = super::plan(&found, Have::default(), With::default());
        assert_eq!(talking.downloads.iter().map(|d| d.to).collect::<Vec<_>>(), ["models/a", "models/m"]);
        let nothing = super::plan(&found, Have::default(), With::ALL);
        assert_eq!(nothing.to_download(), 70 + 200 + 30 + 20);
    }

    #[test]
    fn nothing_to_do_when_everything_is_there() {
        let voice = download("models/a", Part::Voice, 100);
        let plan = plan(&[(&voice, Found::InPlace)], Have { ffmpeg: true }, With::ALL);
        assert!(plan.is_empty());
        assert!(plan.listing().is_empty());
    }

    const MOST_DISK: u64 = 10_000_000_000;

    #[test]
    fn a_new_computer_needs_10_gb_free_at_most() {
        let found: Vec<_> = DOWNLOADS.iter().map(|d| (d, Found::Missing { have: 0 })).collect();
        let everything = plan(&found, Have::default(), With::ALL);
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
        let plan = Plan { downloads: vec![parakeet, &UFREN], ..Plan::default() };
        let lines = plan.listing();
        assert_eq!(lines[0], " 652.3 MB  Parakeet TDT 0.6B v2, hearing, from huggingface.co/csukuangfj (CC-BY-4.0)");
        assert_eq!(lines[1], "  2.50 GB  UFren 0.3, the Mind, from ollama.com/ukoo (Apache-2.0)");
        assert_eq!(host(EYES.url), "ollama.com");
        assert_eq!(host(EMBEDDINGGEMMA.url), "huggingface.co/ggml-org");
    }

    #[test]
    fn a_computer_under_12_gb_gets_the_small_mind() {
        assert_eq!(built_in_mind(Some(8 << 30)).to, "models/minds/ufren-0.3-1.7b.gguf");
        assert_eq!(built_in_mind(Some(16 << 30)).to, "models/minds/ufren-0.3-4b.gguf");
        assert_eq!(built_in_mind(None).to, "models/minds/ufren-0.3-4b.gguf");
        let minds: Vec<_> = downloads(&UFREN_SMALL).filter(|d| d.part == Part::Mind && !d.is_archive()).map(|d| d.to).collect();
        assert_eq!(minds, ["models/minds/ufren-0.3-1.7b.gguf"]);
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
    fn a_mac_without_an_apple_chip_an_old_macos_or_8_gb_stops() {
        assert!(check_windows("x86_64", 8_465_000_000).is_empty(), "an 8 GB laptop with some given to its graphics");
        assert_eq!(check_windows("aarch64", 16 << 30).len(), 1);
        assert_eq!(check_windows("x86_64", 4 << 30).len(), 1);
        assert!(check_linux("aarch64", 7_665_088 << 10, Some((2, 39))).is_empty(), "an 8 GB Orin Nano on JetPack 7.2, less what it keeps");
        assert!(check_linux("x86_64", 16 << 30, Some((2, 35))).is_empty(), "Ubuntu 22.04");
        assert!(check_linux("x86_64", 16 << 30, None).is_empty(), "another C library, which setup doesn't judge");
        assert_eq!(check_linux("aarch64", 8 << 30, Some((2, 35))).len(), 1, "JetPack 6.2, on Ubuntu 22.04");
        assert_eq!(check_linux("x86_64", 16 << 30, Some((2, 31))).len(), 1, "Ubuntu 20.04");
        assert_eq!(check_linux("aarch64", 3_700_000 << 10, Some((2, 39))).len(), 1, "a 4 GB board");
        assert_eq!(check_linux("arm", 8 << 30, Some((2, 39))).len(), 1);
        assert_eq!(glibc("glibc 2.35\n"), Some((2, 35)));
        assert_eq!(glibc("glibc 2.41.9000"), Some((2, 41)));
        assert_eq!(glibc(""), None);
        assert!(check_mac("aarch64", "26.5", 24 << 30).is_empty());
        assert!(check_mac("aarch64", "15.0", 17_179_869_184).is_empty(), "macOS's count for a 16 GB Mac");
        assert!(check_mac("aarch64", "15.0", 8_589_934_592).is_empty(), "an 8 GB MacBook Air, which gets the 1.7B");
        assert_eq!(built_in_mind(Some(8_589_934_592)).to, "models/minds/ufren-0.3-1.7b.gguf");
        assert_eq!(check_mac("x86_64", "15.1", 32 << 30).len(), 1);
        assert_eq!(check_mac("aarch64", "13.6.1", 32 << 30), ["Ukoo OS needs macOS 14 or later; this Mac has 13.6.1."]);
        assert_eq!(
            check_mac("aarch64", "15.0", 4 << 30),
            ["Ukoo OS needs 8 GB of memory or more: Fren uses about 5 GB as it talks, and this Mac has 4 GB."]
        );
    }
}
