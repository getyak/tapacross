# Credits and boundaries

TapAcross (previously Sidehand and VeloTap) is an independent implementation. It is not affiliated with OpenAI, Apple or Appium. The repository contains its own Rust engine, Swift overlay and desktop worker, browser UI, profiles and tests. It does not redistribute a signed runner, phone session, model weights, voice recordings or the upstream USB bridge.

- [iPhone Use](https://github.com/zhongerxin/iPhone-use), MIT, copyright © 2026 ZHONG XIN. TapAcross uses the installed bridge as a separate process and follows its lock, session and pause conventions. See [its license](https://github.com/zhongerxin/iPhone-use/blob/main/LICENSE).
- [Appium WebDriverAgent](https://github.com/appium/WebDriverAgent) provides XCTest device operations. It is managed by iPhone Use.
- [Freefall](https://github.com/walidboulanouar/freefall/tree/e369e3ecf6733df6e6de389d2050f487c8f361cf) inspired speculative recognition, adaptive endpointing, foreground checks and [live tool result handling](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/live/agent.py#L392-L411). TapAcross implements those ideas independently.
- [Codex app-server](https://developers.openai.com/codex/app-server/) supplies the signed-in model session. [Playwright](https://github.com/microsoft/playwright) supplies browser automation. Both are separate installations.
- [sherpa-onnx](https://k2-fsa.github.io/sherpa/onnx/sense-voice/pretrained.html) runs the [quantized SenseVoice model](https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17). The installer downloads the weights separately. Review the upstream [SenseVoice](https://github.com/FunAudioLLM/SenseVoice) model terms before redistribution.
- [yt-dlp](https://github.com/yt-dlp/yt-dlp) is an optional, separately installed command-line tool for public YouTube captions.
- [whisper.cpp](https://github.com/ggml-org/whisper.cpp) is the optional alternative local speech server. The download script fetches [converted Whisper weights](https://huggingface.co/ggerganov/whisper.cpp) separately. See the [Whisper license](https://github.com/openai/whisper/blob/main/LICENSE).
- [Open Skydive](https://github.com/Rikinshah787/open-skydive/blob/786b784db7d20a803b5328fbe234c89ab324a5ec/src/agent/live.rs#L803-L824) informed the decision to keep listening while an action is running. [Skydive](https://openai.com/index/meet-skydive/) is a reference for the interaction.
- [Open iPhone Use](https://github.com/semsturgut/open-iphone-use) and [xhoantran/iphone-use](https://github.com/xhoantran/iphone-use) are alternative device transports. Neither is linked into this prototype.

Rust dependencies are pinned in Cargo.lock. The MIT license applies to the original project code. Upstream code and services retain their own terms.
