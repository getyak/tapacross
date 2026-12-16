# Native controller, versions 0.2 and 0.3

This is the historical Sidehand implementation. See [current setup](../README.md#build), [speech experiments](voice-context.md) and [the later live agent](live.md).

Control–Option–Space toggled the input bar. Clicking the microphone enabled speech. Option-click recorded a complete utterance for manual submission with the blue arrow. The manual gate rejected recordings beyond about 16 seconds. Stop cancelled pending work, including the preview. An issued gesture could still complete.

## Execution

The [Skydive demonstration](https://openai.com/index/meet-skydive/) informed the interruptible overlay. [Open Skydive](https://github.com/Rikinshah787/open-skydive/blob/786b784db7d20a803b5328fbe234c89ab324a5ec/src/agent/live.rs#L803-L824) informed the separation of input and execution. The [AppKit client](../native/main.swift) surfaced the active task and stop control. [Audio processing](../native/Audio.swift) began local recognition and phone reads during pauses. Speech and typed commands used the same executor.

The early parser validated the entire sentence before dispatch. Independent Mac and phone actions ran together. A sequential clause waited for its predecessor to verify. Opening Calculator and selecting Stopwatch left the timer stopped. A partial success on one device needed reconciliation before retrying. A cancelled prefetch could release a read lock for another attempt without repeating a gesture.

The [Mac worker](../native/Desktop.swift) checked foreground changes. Opening Downloads confirmed only that Finder came forward. Text drafts used unique files in `~/Library/Application Support/Sidehand/Drafts` and a readback before opening TextEdit. The [phone adapter](../src/phone.rs) located tabs from live bounds, issued a 34 ms touch and read back selection. This local vocabulary had limited coverage. See the current [trust boundary](../README.md#tool-interfaces) before enabling network features.

## Recorded results

- Native taps took 556–589 ms to acknowledge. Short W3C touches took 412–461 ms. Both groups verified selection separately.
- One [cold start](../benchmarks/legacy/zh/cold-start.jsonl) took 2,072 ms. An [early two-device run](../benchmarks/legacy/zh/sidehand-dual.jsonl) took up to 1,391 ms. An unavailable preview could prevent dispatch.
- The [installed build](../benchmarks/legacy/zh/dual-installed.jsonl) confirmed both devices in 6/6 alternating text trials, 570–770 ms. A [native input](../benchmarks/legacy/zh/sidehand-native.json) took 666 ms.
- The [development browser](../benchmarks/legacy/zh/sidehand-browser.jsonl) completed 12 trials under one second. The [interrupted replay](../benchmarks/legacy/zh/sidehand-interrupted.jsonl) refused one busy-device tap. Discard timing comparisons for that run because the old harness mispaired results. After pairing by ID, [12/12](../benchmarks/legacy/zh/browser-installed.jsonl) succeeded and 10 finished under one second, median 895 ms and maximum 1,416 ms.
- [A long pause](../benchmarks/legacy/zh/native-partial.jsonl) split one command early. The first clause took nearly six seconds. [Manual submission](../benchmarks/legacy/zh/manual-voice.json) confirmed Calculator at 304 ms and Stopwatch at 805 ms after handing the complete file to Rust. The test bypassed hardware capture and excluded the wait for submission.

Run `node scripts/browser-bench.cjs` with Clock open, preview active and a Chrome virtual microphone. The clock starts at the final voiced block. Each group has 12 synthetic Mandarin trials. Nearest-rank P95 equals the maximum.
