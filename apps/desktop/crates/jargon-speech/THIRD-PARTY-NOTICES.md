# Speech runtime and model attribution

Jargon downloads no speech weights with its source tree. Installation is an explicit user action. Inference uses local files only.

The model files are downloaded from this repository's own GitHub release, <https://github.com/Invictus2347/Jargon/releases/tag/models-v1>, which repeats the notices below. They are unmodified copies of the files named here.

## NVIDIA Parakeet model

Parakeet TDT 0.6B V3 is by NVIDIA, released under Creative Commons Attribution 4.0 International (CC-BY-4.0). Model card: <https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3>. License: <https://creativecommons.org/licenses/by/4.0/legalcode.en>. NVIDIA's model card declares `license: cc-by-4.0`.

The catalog uses the ONNX INT8 conversion by Ilya Stupakov, <https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx> (CC-BY-4.0), downloaded as <https://github.com/Invictus2347/Jargon/releases/download/models-v1/parakeet-v3-int8.tar.gz>. Each model file in the archive matches the SHA-256 that repository publishes; the archive itself is the packaging the Handy project (<https://github.com/cjpais/Handy>) distributes, mirrored byte for byte. It is a converted/quantized derivative, not the original training checkpoint; none of NVIDIA, the conversion's author or Handy endorses Jargon. Exact archive SHA-256: `43d37191602727524a7d8c6da0eef11c4ba24320f5b4730f1a2497befc2efa77`. Exact model-file hashes are pinned in `src/catalog.rs`. AppleDouble resource metadata in the archive is discarded. Jargon does not alter the recognizer's returned text.

## transcribe-rs

Pinned runtime: transcribe-rs 0.3.8, <https://github.com/cjpais/transcribe-rs>. Copyright (c) 2025 Ilya Stupakov. MIT License. Jargon calls the published crate API and does not copy Handy's manager implementation. Handy's MIT-licensed model catalog was consulted for artifact source, hash and model metadata: <https://github.com/cjpais/Handy>.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## ONNX Runtime and ort

transcribe-rs 0.3.8 pins ort and ort-sys 2.0.0-rc.12; their native build downloads ONNX Runtime 1.24.2 from the ort build distributor (`cdn.pyke.io`). This happens during the developer build, not during model load/inference. The native CPU runtime is linked into the resulting application.

ONNX Runtime: <https://github.com/microsoft/onnxruntime>, MIT License, Copyright (c) Microsoft Corporation. All rights reserved. The MIT permission and warranty text above also applies to ONNX Runtime with that copyright notice.

ort: <https://github.com/pykeio/ort>, MIT OR Apache-2.0. Copyright (c) 2023-2026 pyke.io; Copyright (c) 2020 Nicolas Bigaouette. The shipped crate's license files are authoritative; release packaging must retain the dependency license inventory and native runtime notices. Lockfiles pin the exact dependency graph; no runtime downloader is used by the Jargon speech adapter.

## Whisper Small

The optional Whisper Small multilingual model is by OpenAI, under the MIT License, Copyright (c) 2022 OpenAI. Its original model/code license is <https://github.com/openai/whisper/blob/main/LICENSE>. OpenAI's README and license state that both code and model weights are MIT licensed.

The catalog uses the GGML F16 conversion from <https://huggingface.co/ggerganov/whisper.cpp>, mirrored byte-for-byte at <https://github.com/Invictus2347/Jargon/releases/download/models-v1/ggml-small.bin>. Upstream Hugging Face LFS metadata reports exactly 487,601,967 bytes and SHA-256 `1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b`; Jargon's actual downloaded file matches. This is a format conversion of OpenAI's model; neither OpenAI nor the conversion/mirror authors endorse Jargon.

## Whisper Medium, Large Turbo and Large

These optional models are also OpenAI Whisper models, downloaded as GGML files from the same release. OpenAI's Whisper repository license (<https://github.com/openai/whisper/blob/main/LICENSE>) is MIT; the Hugging Face model cards state the licenses below.

- Whisper Large Turbo, <https://github.com/Invictus2347/Jargon/releases/download/models-v1/ggml-large-v3-turbo.bin>. GGML file `ggml-large-v3-turbo.bin`, copied byte for byte from <https://huggingface.co/ggerganov/whisper.cpp> (MIT). Model card: <https://huggingface.co/openai/whisper-large-v3-turbo>, license: MIT.
- Whisper Large (Q5_0), <https://github.com/Invictus2347/Jargon/releases/download/models-v1/ggml-large-v3-q5_0.bin>. GGML file `ggml-large-v3-q5_0.bin`, copied byte for byte from <https://huggingface.co/ggerganov/whisper.cpp> (MIT). Model card: <https://huggingface.co/openai/whisper-large-v3>, license: Apache-2.0.
- Whisper Medium (Q4_1), <https://github.com/Invictus2347/Jargon/releases/download/models-v1/whisper-medium-q4_1.bin>. Model card: <https://huggingface.co/openai/whisper-medium>, license: Apache-2.0. The Q4_1 GGML conversion is not among the files published at <https://huggingface.co/ggerganov/whisper.cpp>; this file is byte-identical to the one the Handy project distributes. For the conversion's terms, see the upstream model card.

Exact sizes and SHA-256 hashes are pinned in `src/catalog.rs`. Neither OpenAI nor the conversion or mirror authors endorse Jargon.

## whisper.cpp

whisper.cpp 1.8.3 is bundled in whisper-rs-sys 0.15.0, MIT License, Copyright (c) 2023-2024 The ggml authors. The MIT permission and warranty text above applies with that notice. Runtime bindings whisper-rs 0.16.0 and whisper-rs-sys 0.15.0 are under the **Unlicense**, not MIT: <https://codeberg.org/tazz4843/whisper-rs>. Exact crate license text:

This is free and unencumbered software released into the public domain.

Anyone is free to copy, modify, publish, use, compile, sell, or distribute this software, either in source code form or as a compiled binary, for any purpose, commercial or non-commercial, and by any means.

In jurisdictions that recognize copyright laws, the author or authors of this software dedicate any and all copyright interest in the software to the public domain. We make this dedication for the benefit of the public at large and to the detriment of our heirs and successors. We intend this dedication to be an overt act of relinquishment in perpetuity of all present and future rights to this software under copyright law.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

For more information, please refer to <https://unlicense.org>.
