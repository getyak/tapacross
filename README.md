# TapAcross

A Rust runtime for voice-driven automation on macOS and a USB-connected iPhone. An AppKit client streams speech to OpenAI or uses local SenseVoice. A persistent Codex app-server session selects tools. An optional local model handles short iPhone requests.

[Build](#build) | [Architecture](#architecture) | [Tool interfaces](#tool-interfaces) | [Latency](#latency) | [Roadmap](#roadmap) | [Tests](#tests)

## Build

Requires macOS, Xcode Command Line Tools, Rust 1.90+, [uv](https://github.com/astral-sh/uv), Node.js with npm, and the [Codex CLI](https://github.com/openai/codex) signed in with ChatGPT. The dynamic tool protocol is experimental. Version 0.9.0 was tested with Codex CLI 0.163.0.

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

To enable the local router, install `llama.cpp` with Homebrew and run [`./scripts/install-live.sh`](scripts/install-live.sh) before launching the app. The script verifies the pinned [Qwen3 0.6B Q8_0](https://huggingface.co/Qwen/Qwen3-0.6B-GGUF) weights (639 MB). The app owns a private Unix socket and the inference process. Launch with `SIDEHAND_LIVE=0` to bypass it. Missing dependencies leave the standard agent available.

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
       |-- native continuous mode --> OpenAI Realtime transcription (optional)
       |  HTTP on 127.0.0.1:18280
       v
Rust / Axum + Tokio
       |-- PCM WAV ---------> SenseVoice on 127.0.0.1:18281
       |-- Unix socket -----> llama.cpp (optional local tool selection)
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

### Streaming speech on macOS

Use the menu bar's OpenAI transcription settings to store a project API key in the login Keychain (service `local.sidehand.openai`, account `transcription`). Select local-only recognition to disable streaming without removing the key. Without a key, recognition is local. Manual recording and the web console always use local ASR. The API key is separate from Codex sign-in. For automated first-time provisioning the signed binary accepts the key on standard input with `--configure-transcription`. It will not overwrite an existing item. Use the menu for replacement and removal.

The [native client](native/LiveTranscription.swift) opens an ephemeral [Realtime transcription](https://developers.openai.com/api/docs/guides/realtime-transcription) WebSocket when continuous listening starts. It streams detected speech with a short onset buffer as 24 kHz mono PCM16. It requests `gpt-live-transcribe`, `minimal` delay and English and Mandarin hints. The `TranscriptionKeywords` user defaults array overrides the bundled product names. Browser tabs and app inventories are never included in the transcription hints. API audio incurs usage charges. Stop closes the socket.

- Deltas update the overlay. The engine can inspect foreground identity, read a native tab bar, warm the mirror and prepare a local plan during speech.
- A short silence commits a transcription segment. Resuming speech withdraws the provisional action ticket. Multiple parts are joined in commit order using server item IDs. A single local endpoint releases the whole turn.
- After endpoint confirmation, an uninterrupted turn can use an early local plan when the streaming draft and full offline recognition agree. The engine checks the utterance, text, catalog, foreground and epoch again. A stale early plan cannot enter the general agent. Only the first result consumes the ticket.
- A disconnect or a missing final after 2.5 seconds falls back to the local transcript. A new utterance can also close an outstanding stream and release the previous confirmed turn through local recognition. Local recognition can miss mixed-language terms. Correlated recognition errors remain possible.

### Turn lifecycle

1. **Prepare.** The [native audio gate](native/Audio.swift) processes 32 ms frames. Voice onset renews the local USB frame lease and sends an asynchronous warm-up hint to SenseVoice. The server skips hints when busy, recently active or under elevated memory pressure. Three quiet frames (96 ms) start speculative ASR. The original endpoint remains at 320 or 512 ms of silence. In local mode the [engine](src/engine.rs) runs recognition, endpoint confirmation and foreground app discovery concurrently.
2. **Commit.** Resumed speech cancels the provisional request. Only a confirmation with the matching request ID releases the transcript. Long utterances can span several recognition windows with one action ticket at the end. The default [SenseVoice configuration](scripts/sensevoice.py) expects 16 kHz mono PCM16 and recognizes Mandarin.
3. **Select.** The [local router](src/live.rs) batches up to four single-token predictions during the silence window. A general tool selector and a surface-specific selector each have a separate verification prompt. Seven cached prefixes share one local model. A latency target never decides whether an utterance is a valid command. App mentions bind to an unambiguous entry in the device catalog. Examples in the prompts guide inference. No transcript triggers a tool by string comparison. The local subset covers launch, home, current app, mirror visibility, profiled tab bars and evidence-backed video swipes. Scores are heuristics. Correlated errors remain possible.
4. **Dispatch.** Confirmed local actions use the same device checks as other phone tools. The next general turn gets the last local request and result. On disagreement, timeout or unsupported intent, the [agent loop](src/agent.rs) sends the transcript, foreground context, and possible installed app names to an ephemeral model thread. It caches completed tool results by call ID within the turn. Repeating the same call ID returns the cached result. A fresh ID can still repeat an action.
5. **Interrupt.** Stop or a newer committed turn advances the controller epoch. The previous turn loses permission to publish progress or dispatch further steps. An action already sent to the OS can still complete.

### Execution strategy

[Skydive](https://openai.com/index/meet-skydive/) overlaps audio, video and actions in the model. Its published visual reaction test measures seeing a change and clicking. [Freefall](https://github.com/walidboulanouar/freefall/blob/307266048d244255a2cdff363296aaa06a07025c/src/freefall/live/agent.py#L271-L398) runs audio, frame and event loops concurrently, sends changed regions when supported and tracks asynchronous tools by call ID. Its [step 9 fixture](https://github.com/walidboulanouar/freefall/blob/307266048d244255a2cdff363296aaa06a07025c/benchmarks/speed-step9-after.json) uses a simulated planner.

The local path processes audio and frames on the Mac. It uses the endpoint window to prepare a candidate, then dispatches after confirmation. For a warm launch, time to acknowledgment is approximately the larger of the silence window and the preparation path, plus device checks and activation. The preparation path includes 96 ms of silence, ASR and batched tool selection. Exclusive foreground confirmation can outlast both. A delayed foreground gets a slower read-only reconciliation pass, including when the activation response was lost. A subsequent tap still requires its own checks.

### Parallel observations

The engine reads foreground identity alongside speech recognition. A native app with a tab profile can provide a provisional accessibility snapshot while speech and model work continue. The engine checks the foreground again at commit. It discards expired snapshots and rejects missing or ambiguous controls. It never taps on a provisional turn.

On TikTok and Douyin, local Vision OCR starts as soon as the phone identifies the foreground app, overlapping recognition and routing. Other apps request OCR on demand. For a short-video swipe, the model must agree on the direction and a [local frame check](src/transition.rs) must find navigation, a caption and a vertical interaction rail. OCR works in viewport-relative coordinates. The engine refreshes stale evidence before sending a single gesture. It checks newer frames for changed content, matching navigation and a consistent app identity. If the evidence stays ambiguous, the receipt reports an unconfirmed gesture. This heuristic can miss videos from the same creator, sparse captions and uncommon layouts.

### Application resolution

On launch the controller opens the Codex thread without submitting a synthetic prompt. The first generation belongs to the user. For `iphone.open`, send `{"op":"open","app":"Clock"}`. The legacy `arg` field still works. The [resolver](src/apps.rs) uses verified device entries and built-in profiles, reloads changed cache and alias files, and rejects conflicting targets. `iphone.apps` returns parallel `apps` and `bundle_ids` arrays. A successful launch includes the observed bundle ID. Acknowledgment, first observation in the active app list and exclusive foreground verification are distinct milestones. A transition with two active bundles cannot release a dependent tap. Speech similarity only supplies hints to the model.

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

Routine phone reads leave the mirror closed. Voice onset and explicit previews request local frames. The reader opens without activating the Mac app and queues results during editing. Pinning holds the current page. Use the viewfinder button to read accessible phone text directly, with local OCR as a fallback. Summary requests send that page to the configured model. An [anchored annotation](native/Margin.swift) needs a unique visible Accessibility match. Ambiguity falls back to the reader. Scrolls, focus changes or invalid geometry dismiss the margin note.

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
| `/api/live/preview/{turn}` | Local read-only preparation for a draft. |
| `/api/live/prepare/{turn}/{id}` | Hold the audio candidate and decode a fallback while the cloud transcript settles. |
| `/api/live/agree/{turn}/{id}` | Compare a candidate with the local decode and check that a local plan is available. |
| `/api/live/final/{id}` | Release a matching ticket once. The original end route still supports cancellation and local fallback. |
| `/api/stop` | Interrupt the active turn and return the new epoch. |

**Trust boundary.** The [HTTP guard](src/web.rs) checks Host, Origin, and a custom header. Local processes can supply all three. Keep both services on loopback. JPEG frames remain local. Continuous voice with cloud transcription enabled sends speech audio and vocabulary hints to OpenAI. Confirmed transcripts, app names, and requested tool results can reach ChatGPT, including page text, OCR output, and captions. Tools can modify real accounts.

### MCP over stdio

Run `python3 scripts/tapacross-mcp.py` from a trusted MCP host with the controller running. The bridge exports the live registry with a `tapacross_` prefix plus `observe`, `run_task`, `tasks`, `task_status`, `point`, `decide`, `stop`, `set_mode` and `device`. Point places a visual marker. Decide returns literal matches and the underlying observation. Stop interrupts the controller, including other jobs. A transport timeout leaves execution uncertain. Recheck before retrying a write.

## Latency

### Reproduce a launch

Use an unlocked test phone in Clock with a stationary screen. The [driver](scripts/live-bench.py) requires Pillow, FFmpeg and the macOS Tingting voice. It replays PCM through the [Swift gate](tests/VoiceReplay.swift), schedules the resulting HTTP requests at their original offsets and reads the USB preview in memory. Supply a phrase and the expected bundle ID. The driver opens real apps and returns to Clock after each successful trial.

```sh
python3 scripts/live-bench.py "$PHRASE" "$EXPECTED_BUNDLE" --runs 10
```

Times start at the end of the last voiced 32 ms frame. `ack` includes the WDA activation response. `seen` is the first active list containing the destination. `changed` is the receipt time of the first USB frame whose center region differs from the pre-command baseline by more than 10 mean absolute grayscale levels. Animation alone can cross this threshold. `verified` requires the target as the only foreground app and receipt of the final reply. The driver independently checks the bundle again. These measurements exclude microphone hardware, speech duration and feed playback readiness.

For a read-only tab test, pass a phrase asking for the visible labels. For a tab change, first select a different tab on the test device. Supply the expected label as a substring. A swipe test requires a foreground feed. Navigation tests leave the selected tab or video in place. Each run records incomplete verification and stops on an unexpected outcome.

```sh
python3 scripts/live-bench.py "$LIST_TABS" com.apple.mobiletimer --op tabs --expect "$LABEL"
python3 scripts/live-bench.py "$SWITCH_TAB" com.apple.mobiletimer --op tab --expect "$LABEL"
python3 scripts/live-bench.py "$NEXT_VIDEO" "$FEED_BUNDLE" --op swipe
```

### Streaming transcription, 0.9.0 build 22

In a [three-utterance run](benchmarks/live-transcription-090.json), the Swift harness sent synthetic Mandarin speech over one real WebSocket connection and used the installed engine with iPhone Clock. The first tab read finished 1,569 ms before speech ended. The verified reply arrived 1,339 ms after speech ended. One short imperative was misheard and rejected by the harness. The last request targeted an already selected tab. A separate replay tested an actual tab change and duplicate rejection. The trace distinguishes these from live cloud action timings.

### Physical iPhone, 0.8.0

#### Clock, builds 18 and 20

The [navigation trace](benchmarks/iphone-navigation-080.json) covers two spoken Clock tab queries and three changes of selection per build. In build 20, queries returned verified names in 539 and 532 ms. The three selected-tab highlights appeared after 624, 594 and 848 ms. Final replies arrived after 852, 855 and 1,116 ms. Each figure includes endpoint detection using replayed speech. Typed requests exclude it.

A repeated request for the ordered tab labels took 275 ms on build 18, 324 ms on build 20 and 14,911 ms on 0.7.0. The older build made a cloud model turn. The newer build checked the native controls and returned their labels directly. The general model path can still take several seconds. Timing samples from a single device cannot establish tail latency.

#### Douyin, builds 18 through 20

The trace retains unconfirmed trials. In build 18, a swipe to a live card took 3,757 ms to enter the gesture handler. The new card lacked the interaction rail. In build 19, OCR ran alongside speech and model work. The gesture handler started at 770 ms but the new rail had moved by 4.7% of the viewport height. Neither trial passed verification. The two trials had different ASR and model latencies, so the difference cannot be attributed to OCR scheduling alone.

Build 20 also checks for uniform movement across at least three controls with completely different values. The same foreground, stable navigation, a newer frame and changed captions are still required. On a warm reverse and forward pass between the same two items, the gesture handler started at 460 and 500 ms. WDA acknowledged at 958 and 988 ms. Verified replies arrived at 1,337 and 1,386 ms. Gesture start excludes WDA setup and rendering. These samples do not measure playback continuity or validate TikTok.

### Physical iPhone, 0.7.0 build 16

[Raw measurements](benchmarks/iphone-launch-070.json) from one Apple M3 host, the same USB phone and a warm local router. Each destination used one repeated synthetic Mandarin instruction. All ten transitions reached the expected foreground. Nine first-frame changes occurred within one second. These samples measure repeated launches, not intent accuracy on unseen speech.

| Destination | Runs | Median WDA ack | Median changed frame | Slowest changed frame | Median verified reply |
| --- | ---: | ---: | ---: | ---: | ---: |
| Douyin | 6 | 628 ms | 682 ms | 711 ms | 1,384 ms |
| Rednote | 4 | 679 ms | 746 ms | 1,195 ms | 1,425 ms |

The slowest trial spent 834 ms in ASR. A separate complete-WAV replay through `/api/voice` bypassed endpoint detection. Douyin returned a verified reply in 982–1,077 ms (median 1,026 ms, four trials). One 0.6.1 run with the same fixture took 13,236 ms including a generated reply. The local path builds the reply from device evidence. A general text request to read the current Clock tabs still took 14,911 ms on the ChatGPT path, including 8,723 ms from agent turn start to the first tool call.

### Earlier measurements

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
| 1. Trace the full turn | Extend the replay timeline to live microphone sessions, including capture timestamps and actual window presentation. | Report cold and warm p50/p95 separately, with sample counts, failed turns, and device details. |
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
swiftc native/LiveTranscription.swift tests/Live.swift -o target/livecheck
target/livecheck
swiftc native/Canvas.swift tests/Pages.swift -o target/pagecheck
target/pagecheck
```

Run `python3 tests/late-foreground.py` after a release build to simulate a delayed transition and a lost activation acknowledgment with isolated local stubs. Both cases must issue exactly one activation request. With a running seven-slot server, set `SIDEHAND_LIVE_SOCKET` to its socket path and run `cargo test --locked live::tests::real_ -- --ignored --test-threads=1` for the model regression suite.

The optional integration tests require the dependencies installed above. The speech fixtures use FFmpeg and the macOS Tingting voice. The Chrome test brings a temporary profile to the foreground and checks that inactive tabs and input values stay out of the page snapshot.

```sh
~/.cache/sidehand/asr/bin/python -B tests/speech.py
NODE_PATH="$HOME/.cache/sidehand/node_modules" node tests/page.cjs
```

For a live device check, start the app, put Clock in the foreground on an unlocked test iPhone, and run `python3 scripts/bench.py`. It changes Clock tabs, interrupts a model turn, and consumes model quota. The fixture asserts a specific tool sequence, so a different valid plan can fail the test.

[MIT license](LICENSE) | [Dependencies and attribution](NOTICE.md)
