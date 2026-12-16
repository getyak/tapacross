# The first iPhone executor

VeloTap was the original phone-only prototype. This note documents its timing boundaries. See the [current architecture](../README.md#architecture) for the implementation in use today.

## A 720 ms Clock transition

One [Stopwatch replay](../benchmarks/legacy/zh/clock-final.jsonl) illustrates why the durations cannot be summed. The clock starts when Rust receives the **complete audio file**.

| Elapsed | Observation |
| ---: | --- |
| 103 ms | The prefetch returned the current UI. |
| 120 ms | Local transcription finished. |
| 135 ms | The executor issued a tap using the observed button bounds. |
| 621 ms | The phone acknowledged the gesture. |
| 720 ms | The selected tab matched the request. |

The [phone adapter](../src/phone.rs) reused the local iPhone Use session, pause signal and operation lock. The [frame reader](../src/frames.rs) retained the latest frame. The executor checked the foreground app and orientation before resolving a label. Clock additionally exposed an orange selection highlight. The App Store used structural evidence alone. Missing visual samples are not evidence of a frame change.

## Repeated trials

One Mac and a portrait iPhone cycled through Stopwatch, Timer, Alarms and World Clock three times per input mode. Speech used the macOS Tingting voice. Percentiles use nearest rank over successes. At this sample size P95 is the slowest success.

| Run | Input | Correct | Under 1 s | P50 / P95 (ms) |
| --- | --- | ---: | ---: | ---: |
| [1](../benchmarks/legacy/zh/clock-bench.jsonl) | Text | 12/12 | 12/12 | 714 / 809 |
| 1 | Audio | 12/12 | 9/12 | 856 / 1167 |
| [2](../benchmarks/legacy/zh/clock-retest.jsonl) | Text | 12/12 | 12/12 | 700 / 834 |
| 2 | Audio | 11/12 | 10/12 | 749 / 1181 |
| [3](../benchmarks/legacy/zh/clock-final.jsonl) | Text | 12/12 | 12/12 | 705 / 858 |
| 3 | Audio | 12/12 | 12/12 | 720 / 860 |

Run 2 refused an Alarm tap when the visual highlight disagreed with the selected item. A [seven-step sequence](../benchmarks/legacy/zh/cross-app.jsonl) across Clock and the App Store took 5,134 ms. Each timestamp is cumulative. The checks cover the foreground bundle or tab, excluding content load.

## Endpoint detection and cancellation

The [browser harness](../scripts/browser-bench.cjs) used a Chrome virtual microphone and an active preview. Measure browser_ms from the final voiced block to the verified reply. This includes endpoint detection and excludes hardware capture and the final repaint. The engine's total_ms starts at a different point once preparation overlaps speech.

| Pipeline | Correct | Under 1 s | P50 / P95 (ms) |
| --- | ---: | ---: | ---: |
| [Wait for endpoint](../benchmarks/legacy/zh/browser-before.jsonl) | 12/12 | 6/12 | 959 / 1724 |
| [Prepare during silence](../benchmarks/legacy/zh/browser-final.jsonl) | 12/12 | 9/12 | 952 / 1195 |

The median changed by just 7 ms. Each configuration ran once under variable load. The early gate prepared after two silent 32 ms blocks and confirmed after five. Longer pauses could split a sentence. Resuming, withholding confirmation or stopping [prevented dispatch](../benchmarks/legacy/zh/cancel.jsonl), including after a late confirmation. In a [100 ms pause test](../benchmarks/legacy/zh/pause.json), the second clause invalidated the complete command. World Clock remained selected. Stop cancels pending steps. An issued tap may still land.

## Design references

[Open Skydive](https://github.com/Rikinshah787/open-skydive/blob/786b784db7d20a803b5328fbe234c89ab324a5ec/src/agent/live.rs#L803-L824) informed the overlapping streams. [iPhone Use](https://github.com/zhongerxin/iPhone-use) and [WebDriverAgent](https://github.com/appium/WebDriverAgent) provided a reusable session and selected-state checks. [Open iPhone Use](https://github.com/semsturgut/open-iphone-use) and [Bluetooth input](https://github.com/xhoantran/iphone-use) offered alternative control paths. The connected test device already exposed structural feedback over USB. The resident [whisper.cpp](https://github.com/ggml-org/whisper.cpp) recognizer still needed accent and noise tests.

A proposed note capture flow binds a reference to the visible source and timestamp, presents a draft, then verifies the saved identifier. The prototype did not implement that flow.
