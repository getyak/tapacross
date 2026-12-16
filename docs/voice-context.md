# Speech and device context in 0.3

The phone icon opened a read-only mirror with phone and Mac foreground labels. Device queries used current observations. On a phone showing Clock, asking for the bottom tabs and selecting World Clock used labels from that screen. Opening Stopwatch only changed tabs.

## Endpoint and recognition

An early Whisper prompt listed actions. One recording asking for the foreground app was transcribed as an instruction to open Calculator. Moving to [SenseVoice](https://k2-fsa.github.io/sherpa/onnx/sense-voice/pretrained.html) without action hints still produced an incorrect transcript on that sample, but the parser rejected it.

[Freefall's early pass](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/audio/early.py) and [noise estimation](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/audio/vad.py) informed concurrent recognition and screen reads. This version used 320 ms of silence for short commands and 512 ms for longer speech. Continuation invalidated the provisional result. Option-click supported manual submission for longer pauses. Use the stop control for urgent interruptions. Speech can be misheard and a dispatched tap may complete.

[Local actions](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/instant.py) worked well when the target was clear. Swift supplied foreground and focus, Rust parsed Mandarin, and iPhone Use handled USB.

## Measurements

| Trial | Observation |
| --- | --- |
| [56 paired clips](../benchmarks/legacy/zh/voice-asr.jsonl) | Exact matches rose from 22 to 31. Median request time fell from 143 to 99 ms and P95 from 1,185 to 185 ms. |
| [Native replay](../benchmarks/legacy/zh/voice-native.jsonl) | 12/12 correct, 11 under one second. Median 895 ms, maximum 1,405 ms. |
| [Chrome virtual microphone](../benchmarks/legacy/zh/voice-browser.jsonl) | 12/12 correct, 11 under one second. Median 920 ms, maximum 1,003 ms. [Previous build](../benchmarks/legacy/zh/browser-installed.jsonl) measured 895 and 1,416 ms. |
| [Two-device command](../benchmarks/legacy/zh/voice-dual.jsonl) | Calculator and Stopwatch confirmed at 2,889 and 1,638 ms after speech ended. |
| Isolated Chrome | Next tab took 74 ms. The test page recorded a 700 px scroll. The controller could not verify distance and halted dependent actions. |

The paired test matched synthetic Mandarin audio by SHA-256, normalized punctuation, whitespace and selected script variants and included curl overhead. Base results stayed at 17/28. Extended results rose from 5/28 to 14/28. Fast Eddy speech remained challenging. A development cold request reached 3,423 ms.

The Clock test measured the final voiced block through verified selection, using nearest rank. Swift received 32 ms blocks on a dedicated thread with request IDs. Earlier main-queue batching caused four timeouts, one unknown tap and mispaired timings. These replays bypassed microphone hardware.

## Reproduction

Use `scripts/install-speech.sh`, then run the harness against the active service.

```sh
python3 scripts/speech-bench.py .local/base --engine sensevoice
python3 scripts/speech-bench.py .local/extra --engine sensevoice --extended
```

Browser tab navigation and scrolling require Accessibility. Installed phone apps come from the device cache. To add a local display alias, use `{"org.example.Reader":["Bookshelf"]}` in `~/.config/sidehand/phone-names.json` and restart. Aliases do not train the model.
