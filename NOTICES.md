# Notices

Ukoo OS is free software: you can share and change it under the GNU Affero General Public License, version 3 or (at your option) any later version ([LICENSE](LICENSE)). It comes with no warranty. Copyright © 2026 the Ukoo OS authors.

The names Ukoo, Ukoo OS, Fren and UFren and the giraffe-head logo aren't covered by these licences (the README's "The Ukoo name and logo").

Ukoo OS runs on the work of others, under their licences.

## In this repository, under other licences

| File | Licence | Source |
|---|---|---|
| `crates/engine/src/body/page/rough.js`, rough.js 4.6.6 | MIT (`rough.js.LICENSE` beside it) | © 2019 Preet Shihn, github.com/rough-stuff/rough |
| `crates/engine/src/body/page/fonts/archivo-*.woff2` | SIL Open Font License 1.1 | Archivo, © 2016 The Archivo Project Authors, github.com/Omnibus-Type/Archivo |
| `crates/engine/src/body/page/fonts/martian-mono-*.woff2` | SIL Open Font License 1.1 | Martian Mono, © 2021 The Martian Mono Project Authors, github.com/evilmartians/mono |
| `crates/engine/src/body/page/fonts/kalam-*.woff2` | SIL Open Font License 1.1 | Kalam, © 2014 Indian Type Foundry |
| Parts of `crates/core/src/phonemes.rs` (named in its header), changed | Apache-2.0 (`crates/core/src/phonemes/misaki.LICENSE`) | misaki's `en.py`, © hexgrad, github.com/hexgrad/misaki |

## Inside the programs Ukoo ships

The Ukoo app and its DMG, the Mac bundle, the Windows installer, and the Linux AppImage and .deb.

| Part | Licence | Source |
|---|---|---|
| sherpa-onnx 1.13.8, its build without speech synthesis, for hearing | Apache-2.0 | github.com/k2-fsa/sherpa-onnx. Inside it: kaldi-native-fbank, kaldi-decoder, kaldifst, OpenFst and simple-sentencepiece (Apache-2.0); Eigen (MPL-2.0, unchanged, source at gitlab.com/libeigen/eigen); nlohmann/json (MIT); hclust-cpp (BSD-2-Clause) |
| ONNX Runtime 1.28 | MIT | github.com/microsoft/onnxruntime, with its third-party notices |
| SQLCipher 4.14 (community edition) and SQLite, built into the program | BSD-3-Clause (© Zetetic LLC); public domain | github.com/sqlcipher/sqlcipher |
| OpenSSL 3, built into the Windows program | Apache-2.0 | openssl.org |
| Microsoft's WebView2 loader and Visual C++ runtime, on Windows | Microsoft's licence terms | microsoft.com |
| The Rust crates the programs are built from | Each crate's own: MIT, Apache-2.0, BSD-3-Clause, ISC, Zlib, Unicode-3.0, MPL-2.0 (unchanged; source on crates.io), BSL-1.0, Unlicense or 0BSD | listed in `Cargo.lock` |
| The "Hey Fren" detector (`models/keywords/any-voice.onnx`), made by Ukoo | CC BY-SA 4.0 | changed from Whisper tiny.en (OpenAI, Apache-2.0), and learned from the sources below |

The detector learned from voices made with Kokoro v1.0 by hexgrad (Apache-2.0), Chatterbox Turbo by Resemble AI (MIT) and Parler-TTS Mini v1 by Hugging Face (Apache-2.0), cloning readers from LibriSpeech (Panayotov et al., CC BY 4.0) and speakers from Google's crowdsourced Nigerian English set (OpenSLR 70, CC BY-SA 4.0); and from LibriSpeech, the Nigerian English set, YouTube speech in ESPnet's YODAS2 (CC BY 3.0), and the noise, music and babble of MUSAN (Snyder, Chen and Povey; CC BY 4.0, its music under each track's own Creative Commons licence, some CC BY-ND 3.0). None of that audio is in the programs or this repository.

## Downloaded by `ukoo setup`, from their makers to the computer

| Part | Licence |
|---|---|
| Kokoro v1.0, by hexgrad, in sherpa-onnx's packaging: the model, its voices and tokens | Apache-2.0 |
| Kokoro's English dictionary: misaki's US gold and silver dictionaries, by hexgrad, in sherpa-onnx's packaging | Apache-2.0 |
| graphemes_to_phonemes_en_us, by Peter Reid, which says the words the dictionary doesn't hold | Apache-2.0 |
| Parakeet TDT 0.6B v2, by NVIDIA, as k2-fsa converted it to an int8 ONNX model | CC BY 4.0 (creativecommons.org/licenses/by/4.0) |
| TitaNet small, by NVIDIA | Apache-2.0: NVIDIA's model card puts it under the NeMo toolkit's licence |
| Smart Turn v3.2, by Pipecat | BSD-2-Clause |
| Silero VAD, by Silero, in sherpa-onnx's packaging | MIT |
| CED tiny, in sherpa-onnx's packaging | Apache-2.0; its checkpoint CC BY 4.0; its labels from Google's AudioSet (CC BY 4.0, the ontology CC BY-SA 4.0) |
| PDFium, Chromium's PDF library, in Benoit Blanchon's builds | BSD-3-Clause and Apache-2.0, the builds MIT; the archive carries its parts' licences |
| PaddleOCR PP-OCRv3's English line finder and reader, by Baidu, in RapidOCR's ONNX conversions | Apache-2.0 |
| llama.cpp and ggml, by the ggml authors: its server, in their own builds (Metal on a Mac, Vulkan on Windows, and on Linux with an Intel or AMD processor) | MIT |
| UFren 0.3, Ukoo's fine-tune of Qwen3-4B-Instruct-2507 by Qwen (© 2024 Alibaba Cloud) | Apache-2.0 |
| Qwen3-VL 2B Instruct, by Qwen, as ollama.com serves it | Apache-2.0 |
| EmbeddingGemma 300M, by Google, as ggml-org converted it | Gemma Terms of Use (ai.google.dev/gemma/terms) and its Prohibited Use Policy (ai.google.dev/gemma/prohibited_use_policy) |
| ffmpeg, only when the computer has none: Martin Riedl's build on a Mac or Linux, Gyan's on Windows | GPL-3.0-or-later, run as a program of its own |

## Services Fren uses as it runs

- OpenStreetMap's map tiles and Nominatim's place search: map data © OpenStreetMap contributors, under the ODbL, used under the OpenStreetMap Foundation's usage policies.
- Wikipedia and Wikimedia Commons: text under CC BY-SA, pictures under each file's own licence, shown with a link.
- Exa's and Brave's web search, only with keys of your own, under their terms.

## What Fren's models learned from, and what it's tested on

- UFren learned from examples written by qwen3:14b (Qwen, Apache-2.0).
- Some evaluations use data that stays off this repository: the Santa Barbara Corpus of Spoken American English (Du Bois et al., CC BY-ND 3.0 US), OpenStax textbooks (each under its own Creative Commons licence), EdAcc (CC BY-SA 4.0), Common Voice (CC0) and AMI (CC BY 4.0).
