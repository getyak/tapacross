# TapAcross

A Rust runtime for voice-driven automation on macOS and a USB-connected iPhone. A Swift client captures audio, a local speech server transcribes it, and a persistent Codex app-server session selects tools.

[Build](#build) | [Architecture](#architecture) | [Tool interfaces](#tool-interfaces) | [Latency](#latency) | [Roadmap](#roadmap) | [Tests](#tests)

## Build

Requires macOS, Xcode Command Line Tools, Rust 1.90+, [uv](https://github.com/astral-sh/uv), Node.js with npm, and the [Codex CLI](https://github.com/openai/codex) signed in with ChatGPT. The dynamic tool protocol is experimental. Version 0.6.1 was tested with Codex CLI 0.163.0.

```sh
git clone https://github.com/getyak/tapacross.git
cd tapacross
codex login status
cargo build --release --locked
./scripts/install-speech.sh
./scripts/install-browser.sh
./scripts/native.sh
open target/release/Sidehand.app
```

The Cargo package is still named `velotap`. The macOS bundle retains the name `Sidehand.app` and its existing settings paths. Grant Accessibility to the copy you run. Rebuilding with an ad hoc signature may require renewing that grant. Microphone access is only required for voice input.

| Component | Setup |
| --- | --- |
| iPhone | Start [iPhone Use](https://github.com/zhongerxin/iPhone-use) with a signed WebDriverAgent runner. Wait for `READY`, open the preview, and keep the device unlocked. Restart TapAcross if the session ID changes. |
| Isolated browser | Install Google Chrome. The browser installer puts Playwright Core in `~/.cache/sidehand`. |
| Video captions | Install [yt-dlp](https://github.com/yt-dlp/yt-dlp) at `~/.local/bin/yt-dlp` or on the worker's `PATH`. Only public caption tracks are requested. |

To run the web console instead, quit the native app and run `./scripts/start.sh`. Both clients use the same controller port. Set `SIDEHAND_MODEL` and `SIDEHAND_TIER` in the controller environment to override `gpt-6.1-terra` and `priority`. Availability and usage charges depend on the signed-in account.

## Architecture

```text
Swift / AppKit or web client
       |  HTTP on 127.0.0.1:18280
       v
Rust / Axum + Tokio
       |-- PCM WAV ---------> SenseVoice on 127.0.0.1:18281
       |-- JSON-RPC stdio --> Codex app-server <--> ChatGPT
       |-- native worker ---> macOS Accessibility / Vision
       |-- Node.js worker --> Playwright / Chrome
       |-- HTTP ------------> WebDriverAgent
       |-- USB frame feed <-- iPhone Use bridge
       +-- acknowledged events --> SwiftUI reader, mirror and overlays
                                         |
                                  immutable .tapnote revisions
                                         |
                                  devicectl <--> iOS companion
```

### Turn lifecycle

1. **Prepare.** The [native audio gate](native/Audio.swift) processes 32 ms frames. After a pause, it starts transcription six frames (192 ms) before the endpoint. The [engine](src/engine.rs) runs recognition, endpoint confirmation, and foreground app discovery concurrently.
2. **Commit.** Resumed speech cancels the provisional request. Only a confirmation with the matching request ID releases the transcript. Long utterances span several recognition windows and produce one model request. The default [SenseVoice configuration](scripts/sensevoice.py) expects 16 kHz mono PCM16 and recognizes Mandarin.
3. **Dispatch.** The [agent loop](src/agent.rs) sends the transcript, foreground context, and possible installed app names to an ephemeral model thread. It caches completed tool results by call ID within the turn. Repeating the same call ID returns the cached result. A fresh ID can still repeat an action.
4. **Interrupt.** Stop or a newer committed turn advances the controller epoch. The previous turn loses permission to publish progress or dispatch further steps. An action already sent to the OS can still complete.

### Application resolution

On launch the controller opens the Codex thread without submitting a synthetic prompt. The first generation belongs to the user. For `iphone.open`, send `{"op":"open","app":"Clock"}`. The legacy `arg` field still works. The [resolver](src/apps.rs) uses verified device entries and built-in profiles, reloads changed cache and alias files, and rejects conflicting targets. `iphone.apps` returns parallel `apps` and `bundle_ids` arrays. A successful launch includes the observed bundle ID. Speech similarity only supplies hints to the model.

### Device I/O

The [phone adapter](src/phone.rs) serializes device actions with the shared iPhone Use operation lock. For coordinate gestures it saves WebDriverAgent's `snapshotMaxDepth`, sets it to 1, checks the foreground bundle, then dispatches the gesture. A separate Tokio task owns the lock and attempts to restore the previous depth even if the requesting turn is cancelled.

The [frame reader](src/frames.rs) keeps only the newest JPEG in a Tokio watch channel. [Vision OCR](native/OCR.swift) runs on the Mac. The gesture response can include a fresh OCR observation, saving a second model round trip. A receipt with `sent: true` and `verified: false` means the action was dispatched and its effect still needs checking.

## Tool interfaces

[Tool schemas](src/agent.rs) define the operations available to the model. The same registry drives direct local calls and model-selected calls.

| Tool | Execution path |
| --- | --- |
| `computer` | [Accessibility worker](native/Desktop.swift) reads the foreground app, clicks controls, and extracts the active tab's text while skipping editable fields. |
| `browser` | [Playwright worker](scripts/browser.cjs) maintains its own Chrome profile under `~/.cache/sidehand/chrome`. It does not share the active browser's cookies. |
| `iphone` | [UI tree](src/context.rs) for labeled controls and repeated row keys. OCR for animated screens. XML positions use device points. OCR positions use thousandths of the viewport from the top left. |
| `youtube` | [Browser adapter](native/YouTube.swift) selects video links and checks scroll movement. The [caption reader](src/video.rs) matches the video ID before and after fetching subtitles and caches the last track by ID and language. |
| `together` | Runs independent `computer` and `iphone` operations concurrently with `tokio::join!`. |
| `pause_listening` | Signals the native client to stop listening. |
| `find`, `check` | Fetch a live observation and optionally match a literal string in it. Semantic interpretation belongs to the caller. |
| `act` | Dispatch an ordered array of device operations and return per-step receipts. Stops on an error or an explicitly unverified result. |
| `say`, `present` | Send status text, reader pages, drafts, choices, anchored annotations and preview requests to the native client. |
| `draw` | Replace marks by ID on a board, the Mac screen or the phone mirror. |
| `task` | Delegate a goal to an independent model session. Inspect, amend, stop or resume by task ID. |

### Presentation and state

[Workspace](src/workspace.rs) holds a process-local event queue. The [native client](native/Desk.swift) long-polls with the last sequence it consumed. A queued receipt does not confirm presentation or a write. Only one native client should acknowledge the queue. A web-only controller cannot render native events. The task list coalesces pending snapshots. A generation check discards late completions after cancellation. Amend and resume start a new worker with the original goal, amendments and last result. Tasks and unaccepted pages are session-local.

Routine phone reads leave the mirror closed. Explicit previews request frames. The reader opens without activating the Mac app and queues results during editing. Pinning holds the current page. Use the viewfinder button to read accessible phone text directly, with local OCR as a fallback. Summary requests send that page to the configured model. An [anchored annotation](native/Margin.swift) needs a unique visible Accessibility match. Ambiguity falls back to the reader. Scrolls, focus changes or invalid geometry dismiss the margin note.

Draw coordinates are flat `[x, y, ...]` pairs on a 0–1000 scale from the top left. Rectangles use opposite corners. Mirror marks are Mac overlays. They do not inject UI into other iOS apps. The [shared canvas](native/Canvas.swift) renders editable ink on both platforms.

### Optional iPhone companion

Build on a Mac with full Xcode, a paired development device, and an Apple Development identity. Set `DEV_TEAM`, `DEV_SIGN` and `DEV_PROFILE` locally. The profile must cover the device and `com.getyak.tapacross.pocket`.

```sh
./companion/build.sh
xcrun devicectl device install app --device "$PHONE_ID" target/pocket/TapAcross.app
```

The [transfer adapter](native/PocketLink.swift) selects the device from the iPhone Use configuration and respects its pause state and operation lock. Saving to iPhone first commits a local revision, copies the file into the app container, and compares a read-back byte for byte. Import from the notebook tab brings new revisions back to the Mac. Editing either copy creates a child revision. Diverging branches are preserved for manual selection. There is no cloud relay, live merge or background transfer daemon.

Files live in `~/Library/Application Support/Sidehand/Pages` and the companion's Documents directory. They contain readable JSON with the source, body and vector marks. The phone saves edited content when backgrounded. Keep private notes off shared test devices.

### Local API

Inspect the running controller without starting a model turn or operating a device.

```sh
curl --noproxy '*' -fsS -X POST http://127.0.0.1:18280/api/status \
  -H 'Origin: http://127.0.0.1:18280' \
  -H 'X-VeloTap: local'
```

| POST route | Contract |
| --- | --- |
| `/api/tools` | List current model tool schemas. |
| `/api/tool` | Dispatch a structured call such as `{"name":"iphone","args":{"op":"read"}}` without a planning turn. |
| `/api/presentation` | Native client only. Long poll with `{"ack":0}`, then acknowledge the last processed event. |
| `/api/text` | JSON body such as `{"text":"Which app is in front?"}`. Returns the completed turn and tool events. |
| `/api/voice` | A complete PCM WAV utterance. Bypasses the microphone endpoint detector. |
| `/api/prepare/{id}` and `/api/end/{id}` | Start provisional recognition and finish it with a matching `confirm` or `cancel` body on a separate request. Use a UUID for `{id}`. |
| `/api/frame` | Send the last `X-Frame` sequence as `X-After-Frame`. Returns a JPEG, 204 on wait timeout, or 423 when preview access is blocked. |
| `/api/stop` | Interrupt the active turn and return the new epoch. |

**Trust boundary.** The [HTTP guard](src/web.rs) checks Host, Origin, and a custom header. Local processes can supply all three. Keep both services on loopback. Audio and JPEG frames stay local. Confirmed transcripts, app names, and requested tool results can reach ChatGPT, including page text, OCR output, and captions. Tools can modify real accounts.

### MCP over stdio

Run `python3 scripts/tapacross-mcp.py` from a trusted MCP host with the controller running. The bridge exports the live registry with a `tapacross_` prefix plus `observe`, `run_task`, `tasks`, `task_status`, `point`, `decide`, `stop`, `set_mode` and `device`. Point places a visual marker. Decide returns literal matches and the underlying observation. Stop interrupts the controller, including other jobs. A transport timeout leaves execution uncertain. Recheck before retrying a write.

## Latency

In a 0.6.0 native harness, four requests for the same static companion page took **270, 121, 120 and 118 ms** from the scan action to the notebook model. The first request opened the panel. Later requests recognized unchanged content. These timings exclude screen composition, microphone capture and model inference. A separate warm text turn reached `iphone.read` at 5,813 ms, queued `present.read` at 12,008 ms and finished at 17,447 ms. These are individual measurements on one phone.

One warm-session trace from 0.5.1, using a synthetic Mandarin WAV and a physical iPhone. The request advanced a video feed by one swipe. The trace excludes microphone capture and endpoint detection.

| Field | Sample | Clock |
| --- | ---: | --- |
| `asr_ms` | 104 ms | Request start to completed transcription |
| `events[0].first_ms` | 6,093 ms | Agent turn start to first tool request |
| `events[0].dispatch_ms` | 587 ms | Mobile operation timer through gesture dispatch and WDA settings restoration |
| `events[0].result_ms` | 7,142 ms | Agent turn start to tool result, including observation |
| `total_ms` | 12,604 ms | Request start to final model response |

The first tool call took **1,049 ms** from dispatch request to result (`7,142 - 6,093`). The 587 ms dispatch interval falls inside that window. The wait for the first tool request was nearly six times as long as the tool call itself. This single trace cannot establish a latency percentile.

## Roadmap

Proposed work, in implementation order. The checks below define how each change will be evaluated.

| Priority | Implementation | Validation |
| --- | --- | --- |
| 1. Trace the full turn | Carry a turn ID and monotonic timestamps from the last voiced frame through model dispatch, WDA acknowledgment, first changed frame, and final reply. | Report cold and warm p50/p95 separately, with sample counts, failed turns, and device details. |
| 2. Reduce time to first action | Replay identical transcripts and tool schemas against available model and service tier combinations. Prewarm workers while the microphone is active. | Compare time to first correct dispatch, wrong-device rate, and tool calls per task against the current configuration. |
| 3. Verify screen transitions | Bind OCR targets to a frame sequence and foreground bundle. Compare stable UI landmarks before and after a gesture. | Replay stale frames, delayed animations, modal overlays, and duplicate calls. One requested swipe should advance exactly one item. |
| 4. Recover USB sessions | Detect a replaced WDA session, retire the old frame stream, and reacquire the device lock before accepting new actions. | Disconnect during a write and reconnect without restarting the app. An uncertain write must never replay automatically. |
| 5. Resume after process restart | Persist task receipts and explicit checkpoints locally. | Recover unfinished goals without replaying an unverified action. |
| 6. Cross-device revision UI | Group revisions by page ID and expose parent comparisons. | Edit both copies offline, import twice and retain both branches. |

## Tests

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
swiftc native/Audio.swift tests/main.swift -o target/gatecheck
target/gatecheck
swiftc native/Canvas.swift tests/Pages.swift -o target/pagecheck
target/pagecheck
```

The optional integration tests require the dependencies installed above. The speech fixtures use FFmpeg and the macOS Tingting voice. The Chrome test brings a temporary profile to the foreground and checks that inactive tabs and input values stay out of the page snapshot.

```sh
~/.cache/sidehand/asr/bin/python -B tests/speech.py
NODE_PATH="$HOME/.cache/sidehand/node_modules" node tests/page.cjs
```

For a live device check, start the app, put Clock in the foreground on an unlocked test iPhone, and run `python3 scripts/bench.py`. It changes Clock tabs, interrupts a model turn, and consumes model quota. The fixture asserts a specific tool sequence, so a different valid plan can fail the test.

[MIT license](LICENSE) | [Dependencies and attribution](NOTICE.md)
