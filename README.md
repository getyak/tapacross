# TapAcross

Control the current Mac window and a USB-connected iPhone from one menu bar app. Type or speak a request. Read the result, review a draft or mark up a screenshot on the Mac while the phone stays on the task.

[Install with an agent](#install-with-an-agent) · [Terminal setup](#build) · [First run](#first-run) · [iPhone](#connect-a-physical-iphone) · [Architecture](#architecture) · [MCP](#mcp-over-stdio) · [Latency](#latency) · [Roadmap](#roadmap)

https://github.com/user-attachments/assets/419ec0ae-9ca3-41b1-ac84-471566d87eaa

[Watch on YouTube · 2:11](https://www.youtube.com/watch?v=YRlOMhvTTZY) · [Download 1080p at 60 fps](https://raw.githubusercontent.com/getyak/tapacross/main/docs/media/tapacross.mp4?v=20261217) · [English subtitles](docs/media/tapacross.en.srt)

I recorded one session on my Mac with an iPhone connected over USB. I wanted to see how quickly I could give the next command while watching the phone, then switch back to the Mac without starting a new conversation.

| Time | What happens |
| --- | --- |
| 0:00 | The iPhone mirror opens over this GitHub repository. |
| 0:07 | I open TikTok, scroll through comments and ask for the next video several times. |
| 0:57 | I switch to Instagram, open the comments and scroll down. |
| 1:20 | I open RedNote on the phone and return to the Home Screen. |
| 1:35 | I ask TapAcross to open YouTube on my Mac. |
| 1:47 | “Which of these videos is worth watching?” The answer appears at 1:58. TapAcross explains that it used titles and runtimes and hadn't read the captions. |

I spoke Mandarin during the recording. The English voice is a Doubao Seed TTS 3.0 dub added in post. The response panel is the original capture, with an English translation beside it. I cut an ad and the repeated requests during it, shortened some waits and held the final frame for reading. For timing data, see the [device measurements](#latency).

## Install with an agent

Paste this **one line** into a coding agent that can run commands on your Mac.

```text
Install https://github.com/getyak/tapacross on this Mac following INSTALL.md with --extras, connect my USB iPhone if present, and verify each capability. Pause for my sign-in, signing and permission prompts.
```

The [agent runbook](INSTALL.md) covers an existing install, missing tools, interrupted downloads and verification. Any local coding agent can do the setup. TapAcross itself uses the [Codex CLI](https://developers.openai.com/codex/cli/) signed in with ChatGPT for general requests. To let your own agent call the devices directly, see [MCP over stdio](#mcp-over-stdio).

## Build

Start on a Mac. TapAcross 0.10.0 build 33 was tested on Apple silicon with macOS 26.7.3, Swift 6.3, Rust 1.100.1 and Codex CLI 0.163.0. Start with the Mac alone if you have no phone connected.

1. Open Terminal. If Git or Swift is missing, run `xcode-select --install` and finish Apple's installer. Full Xcode is needed for the phone runner.
2. Install [Homebrew](https://brew.sh/) and follow its shell setup instructions, or supply the tools below yourself.
3. In a directory where you want to keep the checkout, run this line once. Choose **Sign in with ChatGPT** if prompted.

```sh
git clone --depth 1 https://github.com/getyak/tapacross.git && cd tapacross && ./scripts/setup.sh --install-deps --extras
```

Omit `--extras` for the smaller Mac install. [setup.sh](scripts/setup.sh) checks dependencies, prepares local speech, builds Rust with the lockfile, compiles Swift, signs the bundle locally and verifies it. It installs a new `$HOME/Applications/Sidehand.app` and opens it. Keep the checkout for diagnostics, updates and MCP. Setup leaves an existing app in place. For a second run, see [Updating](#updating).

| Capability | What to supply | What setup prepares |
| --- | --- | --- |
| Mac, current browser and reader | Git, Swift, Python 3, Rust 1.90+ with Cargo, [uv](https://docs.astral.sh/uv/getting-started/installation/), Codex CLI with ChatGPT access | Native app, Rust controller and [local speech](scripts/install-speech.sh) with Python 3.10, sherpa-onnx and a verified SenseVoice model (about 239 MB) |
| Short phone commands | `--extras` or `llama.cpp` | [Qwen3 0.6B Q8_0](scripts/install-live.sh) (about 639 MB), loaded locally by `llama-server` |
| Public YouTube captions | `--extras` or [yt-dlp](https://github.com/yt-dlp/yt-dlp) | Caption fetch and cache. Requires a video with accessible subtitles. |
| Separate browser session | `--extras` or Chrome, Node.js and npm | [Playwright Core](scripts/install-browser.sh) with a separate Chrome profile |
| Physical iPhone | Node.js, USB, full Xcode, signing and [iPhone Use](#connect-a-physical-iphone) | TapAcross reuses a running device session. The installer leaves pairing to the owner. |
| Optional streaming transcription | An OpenAI project API key | [Native settings](#streaming-speech-on-macos) store the key in the login Keychain. Local mode needs no key. |

`--install-deps` asks an existing Homebrew to install missing Rust, uv and Codex, plus Node.js, llama.cpp, yt-dlp and Chrome with `--extras`. Without that flag, missing tools are reported. Run `./scripts/setup.sh --check --extras` for a prerequisite check without installing or launching. Run `./scripts/setup.sh --build-only` to prepare local speech and build `target/release/Sidehand.app` without signing in, copying or opening the bundle.

## First run

The public name is **TapAcross**. The app is still called `Sidehand.app` on disk and the Rust binary is `velotap`. These names preserve existing settings and integrations.

1. **Check the services.** From the checkout run `python3 scripts/doctor.py --wait`. Look for the controller, a tool count, SenseVoice listening and a planner phase. A missing phone is fine. This check reads local status without opening apps on your phone or making a model request.
2. **Try text first.** Press **Control–Option–Space** or select **Toggle TapAcross** from the menu bar. In **Ask anything…**, type `What app is in front on my Mac? Only report its name.` Press Return. Check the answer against your frontmost app. This tests the signed-in planner and a real tool call.
3. **Enable the current browser.** In **System Settings → Privacy & Security → Accessibility**, allow the copy of `Sidehand.app` you run. Bring a public page to the front in Chrome. Ask `Read the heading of this tab and show it in the reader.` Check the title against the page. The `computer` tool uses the active window. The `browser` tool starts a separate profile without your usual cookies.
4. **Try voice.** Select **Speech recognition → Local · SenseVoice** in the menu bar. Choose **Toggle listening**, allow Microphone access and repeat the first request. Choose **Toggle listening** again to finish. **Record and submit manually** is available for one utterance. **Stop** interrupts an active turn.
5. **Reproduce the summary.** Open a public YouTube video with English captions in the current browser. Ask `Summarize this video in three points with timestamps in the Mac reader.` Open **Reader and board** to revisit it. Compare a timestamp with the original track.

Local speech keeps audio on the Mac. The general planner can send the transcript, foreground context and requested tool results, including page or phone text, to ChatGPT. Cloud speech is a separate, metered option.

## Connect a physical iPhone

TapAcross uses [iPhone Use](https://github.com/zhongerxin/iPhone-use/blob/main/README.en.md) for the USB bridge and a signed WebDriverAgent (WDA) test runner for device actions. The USB bridge was tested with iPhone Use 0.3.16. The [notebook companion](#optional-iphone-companion) is optional.

1. Install full Xcode, open it once and add your Apple account under **Settings → Accounts**. Connect your unlocked iPhone by USB, accept **Trust** and pair it in Xcode's **Devices and Simulators**. Enable [Developer Mode](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device) on the phone and complete the requested restart and confirmation.
2. If the plugin is already installed, skip the clone. Otherwise run the upstream installer from a directory **beside** this checkout and start a new Codex session.

```sh
git clone https://github.com/zhongerxin/iPhone-use.git && (cd iPhone-use && sh scripts/install.sh)
```

3. Give the local Codex agent this instruction. Choose your own device, Apple development team and a unique signing bundle identifier when prompted. Complete any developer trust prompt on the device.

```text
Use iphone-use-setup. Check status first, reuse a healthy runner or pending build, otherwise discover my USB iPhone, configure signing and build and start WDA. Check pua_ready(recover=true, screenshot=false) and report readiness without printing device IDs.
```

4. Wait for `ready=true` and an active, unpaused iPhone Use preview. Quit and reopen TapAcross after pairing or a session change. Pick **Show or hide iPhone** and compare the mirror with the phone. A file check in `doctor.py` alone cannot confirm a live preview.
5. Open Clock on the phone. Ask `Which tab is selected on my iPhone?` Then ask `Show the Stopwatch tab on my iPhone without starting it.` Verify both screens. If app names are missing, refresh the installed-app inventory in iPhone Use, then run `python3 scripts/index-apps.py` from the TapAcross checkout.
6. To try the phone sequence, open TikTok on the iPhone. Say `Open the comments`, `Scroll down`, then `Close the comments`. Watch the mirror after each request. Back on the Mac, ask `Open YouTube on my Mac` and then `Which of these videos is worth watching?`

## Configuration

| Setting | Default or location | When to change it |
| --- | --- | --- |
| `SIDEHAND_MODEL`, `SIDEHAND_TIER` | `gpt-6.1-terra`, `priority` | Select a model and service tier available to your Codex account. Usage and billing depend on that account. |
| `SIDEHAND_LIVE` | Automatic when local dependencies are present | Set to `0` to bypass the local router. |
| `SIDEHAND_ASR_LANGUAGE` | `auto` | Force a supported language for local recognition. |
| Speech recognition | Menu bar, persisted across launches | Choose local, OpenAI Realtime or parallel recognition. |
| Models and browser profile | `$HOME/.cache/sidehand/` | Keep the verified model files when updating. The separate browser profile contains local session data. |
| App labels | `$HOME/.config/sidehand/` | Refresh the device index after app installs or renames. |
| iPhone Use | `$HOME/.local/share/iphone-use/` | Managed by the plugin. Leave session files and locks in place. |

Finder launches do not inherit Terminal exports. To try an override, quit TapAcross and run its executable from Terminal for that session.

```sh
SIDEHAND_LIVE=0 "$HOME/Applications/Sidehand.app/Contents/MacOS/Sidehand"
```

For the web console alone, install Node.js, quit the Mac app, run `./scripts/start.sh` from the checkout and visit [localhost](http://127.0.0.1:18280). Both entry points use the same controller port.

For a standard-API planner (for example OpenAI's Responses API or a DeepSeek Chat Completions endpoint), see [the API planner guide](docs/api-planner.md). `Install TapAcross.command` runs the local setup checklist; the menu bar also has **Permission guide…** for the two macOS permissions.

## Updating

1. Choose **Quit TapAcross**. In the original checkout, review `git status --short`, then run `git pull --ff-only` with your local changes safe.
2. Run `./scripts/setup.sh --build-only --extras` (omit `--extras` for a base install). Wait for the signature check. Keep the current bundle as a backup outside Applications.
3. Copy `target/release/Sidehand.app` into `$HOME/Applications/` and open that copy. Recheck Accessibility if macOS treats the new signature as a different app. Run `python3 scripts/doctor.py --wait` and repeat the typed check. To roll back, quit the new copy and restore the saved bundle.

## Troubleshooting

| Symptom | Next check |
| --- | --- |
| Setup stopped during a download | Restore access to GitHub, Hugging Face, PyPI and the package registries. Retry from the existing checkout. [Speech setup](scripts/install-speech.sh) resumes partial downloads and verifies hashes. For restricted networks, copy the pinned `model.int8.onnx` and `tokens.txt` into `$HOME/.cache/sidehand/` from a trusted install. Python packages and Rust crates still need a cache or network. |
| A port is busy | Run `python3 scripts/doctor.py`. Check `lsof -nP -iTCP:18280 -iTCP:18281 -sTCP:LISTEN`. Quit the known app or console before starting another. |
| No window or no text response | Use the menu bar toggle, check `codex login status` and verify the chosen model and tier. The app uses Codex's experimental dynamic tool protocol. |
| Chrome opens a blank profile | Ask for the **current Mac tab** and check Accessibility on the installed copy. An isolated browser starts with its own session. |
| Captions or optional tools are missing | Run `./scripts/setup.sh --check --extras`. Finder workers search Homebrew and system paths. Codex and yt-dlp can also live in `$HOME/.local/bin/`. A shell-only Node version manager may be invisible to the app. |
| The preview is frozen or the wrong app appears | Unlock the device, finish authentication yourself, check the USB cable and rerun iPhone Use readiness. Restart TapAcross after session changes. Check the current screen before repeating an action. |
| iPhone Use or WDA won't start after an Xcode update | Run [wda-doctor](https://github.com/getyak/wda-doctor) for a read-only check of Xcode, the paired device, the iPhone Use state directory and WDA /status in one pass. |

## Architecture

```mermaid
flowchart TD
    A["AppKit overlay and microphone"] -->|text or WAV| R["Rust controller · Axum on 127.0.0.1 port 18280"]
    A -->|optional PCM stream| T["Realtime transcription"]
    T -->|draft and final text| A
    B["Web console or external MCP host"] -->|local HTTP via client or bridge| R
    R <-->|local WAV| S["SenseVoice · port 18281"]
    R <-->|Unix socket| L["llama.cpp · local predictions"]
    R <-->|JSON-RPC over stdio| G["Codex app-server and ChatGPT"]
    R --> E["Turn ownership and action scheduler"]
    E --> M["Mac Accessibility and Vision"]
    E --> C["Playwright and isolated Chrome"]
    E --> P["WebDriverAgent · USB iPhone"]
    F["iPhone Use frame stream"] -->|fresh frames| E
    E --> W["Receipts and workspace events"]
    W --> V["SwiftUI reader, board and mirror"]
    V <-->|note revisions via devicectl| N["Optional iPhone notebook"]
```

### Follow one request through the system

Consider **“Open the comments”** while a video is playing on the phone.

1. **While you speak**, the [audio gate](native/Audio.swift) tracks speech and silence. The [frame reader](src/frames.rs) keeps a recent image available. The [local router](src/live.rs) can propose an operation while the engine checks the foreground and looks for the control.
2. **At the end of the utterance**, the [engine](src/engine.rs) checks the request ID and current turn. Resuming speech invalidates provisional work. A confident prediction still needs a live target. Ambiguity can send the request to the [general planner](src/agent.rs).
3. **At dispatch**, [navigation](src/engine/navigation.rs) and [mobile operations](src/engine/mobile.rs) share the device connection. Independent reads can overlap. Writes that compete for the same foreground wait for one another. A successful tap and a visible discussion panel are separate observations.
4. **On the next request**, “draft a reply to the first comment” requires fresh row evidence. The [reply code](src/engine/reply.rs) checks recipient identity. The [workspace](src/workspace.rs) can queue a draft for the Mac reader while the phone stays on the thread. Publishing requires a separate action.

A launch can use an indexed app name and verify the foreground through [activation](src/engine/activation.rs). A reply can require reading the thread, generating text and checking that the target is still the same. Compare these paths by measuring time to dispatch **and** time to a verified result.

For a Mac example, the [YouTube adapter](native/YouTube.swift) resolves a result to a video ID in the current browser. The [caption worker](src/video.rs) checks that ID around the fetch. A tab switch during the download can invalidate the evidence. The planner receives the caption text and can publish a timestamped page to the [reader](native/Desk.swift).

[Planner instructions](src/prompts/agent.md) and the paired [English](src/prompts/en) and [Mandarin](src/prompts/zh) model inputs live separately from the device adapters. See the [contributor guide](AGENTS.md), [action and receipt design](docs/realtime-actions.md) and [earlier experiments](docs/design.md).

### Streaming speech on macOS

Use the menu bar's OpenAI transcription settings to store a project API key in the login Keychain (service `local.sidehand.openai`, account `transcription`). Select a recognition mode in the menu bar. The choice persists across launches and respects an existing local-only preference. Without a key, recognition is local. Manual recording and the web console always use local ASR. The API key is separate from Codex sign-in. For automated first-time provisioning the signed binary accepts the key on standard input with `--configure-transcription`. It will not overwrite an existing item. Use the menu for replacement and removal.

The [native client](native/LiveTranscription.swift) opens an ephemeral [Realtime transcription](https://developers.openai.com/api/docs/guides/realtime-transcription) WebSocket when continuous listening starts. It streams detected speech with a short onset buffer as 24 kHz mono PCM16. It requests `gpt-live-transcribe`, `minimal` delay and English and Mandarin hints. The optional `TranscriptionKeywords` user defaults array supplies custom hints. The default is empty. Browser tabs and app inventories are never included in the transcription hints. API audio incurs usage charges. Stop closes the socket.

- Deltas update the overlay. The engine can inspect foreground identity, read a native tab bar, warm the mirror and prepare a local plan during speech.
- **Realtime** (default with a key) opens a revocable ticket with the recording held on the Mac. No local ASR or batch review runs on a successful stream. A draft stable for 65 ms can prepare a grounded app launch or discussion control. The client must confirm the endpoint and recheck the current draft before release. Other operations wait for final text. A missing connection or stream failure releases the local recording for offline decoding. A stalled completion falls back after 2.5 seconds.
- **Local** uses SenseVoice alone. It skips the Keychain and sends no audio to the transcription APIs. Launching with local or parallel mode selected loads the model in a background thread. The first inference shares the same loader. Realtime mode defers this work until fallback or local use. Voice activity, device context and intent preparation still run asynchronously.
- **Parallel** adds speculative SenseVoice decoding to the WebSocket path. A compatible streaming prefix can release a corroborated local launch at the endpoint. A conflicting draft can trigger an additional billed [GPT Transcribe](https://developers.openai.com/api/docs/guides/speech-to-text) review of the complete single-section WAV. An unresolved conflict cancels the ticket.
- Resuming speech invalidates the provisional ticket. The WebSocket receives one commit at the confirmed endpoint. Retired item IDs isolate late completions from subsequent utterances.
- The engine rechecks the utterance, text, catalog, foreground and epoch before dispatch. A stale reservation cannot enter the general agent. Streaming responses include `stream_only`, `stream_early`, `offline_asr_ms` (null if no offline decode finished), `prepare_to_release_ms`, `local_open` and `reused_draft`. Preparation starts during the endpoint window, so these times overlap. Phone activation acknowledgments do not measure visible screen changes.

### Predictive discussion panels

While continuous listening is on, the overlay renews a local USB frame lease. A local image tracker estimates the position and scale of a discussion balloon from its internal apertures and neighboring controls, without a fixed tap position. It keeps only recent measurements. A change in orientation, a second candidate or a missing icon invalidates the track. The tracker sends no screen data to the transcription provider.

On a tracked screen in local or parallel mode, the first ten voiced blocks trigger one local prefix decode while the user is speaking. The text is discarded. Only the complete recording can issue a local request, starting at the first quiet frame. A pair of model votes must identify a single panel-opening action. A revocable ticket may shorten the endpoint to four 32 ms frames (128 ms). Continuing speech cancels the tentative ticket. A late result cannot issue another tap. The engine checks the foreground app and fresh geometry at dispatch, and checks panel movement concurrently with the gesture. A new sheet alone does not verify success. Local OCR must also find discussion evidence. Failure to verify is reported without replaying the gesture.

A stable layout and a readable icon are prerequisites for this shortcut. Other layouts can use the regular agent. This is a measured optimization of a specific gesture. Reply drafts have a separate execution path described below.

### Turn lifecycle

1. **Prepare.** The [native audio gate](native/Audio.swift) processes 32 ms frames. Voice onset renews the local USB frame lease and, in local or parallel mode, sends an asynchronous warm-up hint to SenseVoice. The server skips hints when busy, recently active or under elevated memory pressure. The local path starts speculative ASR after 96 ms and confirms the endpoint after 320 or 512 ms. A tracked control can shorten both intervals as described above. In local mode the [engine](src/engine.rs) runs recognition, endpoint confirmation and foreground app discovery concurrently.
2. **Commit.** Resumed speech cancels the provisional request. Only a confirmation with the matching request ID releases the transcript. Long utterances can span several recognition windows with one action ticket at the end. The default [SenseVoice configuration](scripts/sensevoice.py) expects 16 kHz mono PCM16 and detects the language automatically. Set `SIDEHAND_ASR_LANGUAGE` to override detection.
3. **Select.** The [local router](src/live.rs) batches up to five single-token predictions during the silence window. A general tool selector and a surface-specific selector each have a separate verification prompt. Nine cached prefixes share one local model. A latency target never decides whether an utterance is a valid command. App mentions bind to an unambiguous entry in the device catalog. Examples in the prompts guide inference. The engine can reuse the last positive discussion vote for the same input and app. Current visual evidence is always required. The local subset covers launch, home, current app, mirror visibility, profiled tab bars, tracked discussion controls, ordinal reply drafts and evidence-backed video swipes. Scores are heuristics. Correlated errors remain possible.
4. **Dispatch.** Confirmed local actions use the same device checks as other phone tools. The next general turn gets the last local request and result. On disagreement, timeout or unsupported intent, the [agent loop](src/agent.rs) sends the transcript, foreground context, and possible installed app names to an ephemeral model thread. It caches completed tool results by call ID within the turn. Repeating the same call ID returns the cached result. A fresh ID can still repeat an action.
5. **Interrupt.** Stop or a newer committed turn advances the controller epoch. The previous turn loses permission to publish progress or dispatch further steps. An action already sent to the OS can still complete.

### Execution strategy

[Skydive](https://openai.com/index/meet-skydive/) overlaps audio, video and actions in the model. Its published visual reaction test measures seeing a change and clicking. [Freefall](https://github.com/walidboulanouar/freefall/blob/307266048d244255a2cdff363296aaa06a07025c/src/freefall/live/agent.py#L271-L398) runs audio, frame and event loops concurrently, sends changed regions when supported and tracks asynchronous tools by call ID. Its [step 9 fixture](https://github.com/walidboulanouar/freefall/blob/307266048d244255a2cdff363296aaa06a07025c/benchmarks/speed-step9-after.json) uses a simulated planner.

The local path processes audio and frames on the Mac. It uses the endpoint window to prepare a candidate, then dispatches after confirmation. For a warm launch, time to acknowledgment is approximately the larger of the silence window and the preparation path, plus device checks and activation. The preparation path includes 96 ms of silence, ASR and batched tool selection. Exclusive foreground confirmation can outlast both. A delayed foreground gets a slower read-only reconciliation pass, including when the activation response was lost. A subsequent tap still requires its own checks.

### Parallel observations

The engine reads foreground identity alongside speech recognition. A native app with a tab profile can provide a provisional accessibility snapshot while speech and model work continue. The engine checks the foreground again at commit. It discards expired snapshots and rejects missing or ambiguous controls. It never taps on a provisional turn.

At speech onset, the native client requests a local Vision OCR pass alongside speech recognition. The engine uses visible controls to select an observation strategy. For a short-video swipe, the model must agree on the direction and a [local frame check](src/transition.rs) must find navigation, a caption and a vertical interaction rail. OCR works in viewport-relative coordinates. The engine refreshes stale evidence before sending a single gesture. It checks newer frames for changed content, matching navigation and a consistent app identity. If the evidence stays ambiguous, the receipt reports an unconfirmed gesture. This heuristic can miss videos from the same creator, sparse captions and uncommon layouts.

### Realtime scheduling and replies

Tool requests can finish out of order. The event reader multiplexes model events, cancellation and active futures. A single writer answers every waiting RPC. Identical in-flight reads share work until a mutation intervenes. Calls to the same USB device, browser worker or desktop input resource still serialize. In an `act` batch, omitting `after` preserves sequential behavior. An empty array starts a root. Each number refers to an earlier step whose result must be verified. For example, these first two steps can overlap.

```json
{"steps":[
  {"iphone":{"op":"current"},"after":[]},
  {"computer":{"op":"front"},"after":[]},
  {"iphone":{"op":"read"},"after":[0]}
]}
```

The [reply executor](src/engine/reply.rs) accepts a verified foreground bundle in `app`. Use `collection` to inspect visible row keys, then `reply` with a key and optional single-line `arg`. Without literal text the on-device host model composes while the phone opens the editor. The Mac receives a draft event as soon as text is available. Preflight OCR never supplies the final tap coordinates. Native editors require a unique recipient, matching comment and empty field. A visual-only sheet requires a fresh row match and a recipient placeholder above a recognizable keyboard. OCR is heuristic. It may abstain or misread text and cannot authorize submission.

A verified native draft returns an opaque receipt. With send authorization, pass that receipt, key, app and unchanged text to `submit_reply`. The controller rechecks the editor and claims the receipt on disk before dispatch. Only a new matching reply under the original row confirms success. An uncertain receipt remains pending across restarts. Generic gestures have no such delivery guarantee. Use the [offline fixture](tests/phone/ThreadLab.swift) for send tests.

Local voice requests for an ordinal reply use a separate classification slot. An accepted draft candidate may shorten the local silence window to eight 32 ms blocks. Continued speech before commitment invalidates the candidate. Ambiguous requests, supplied wording and instructions to send go to the planner.

Use `POST /api/timings` with the usual local headers for the latest 128 audio tickets in memory. The native client contributes speech length, provisional chunk, gate and response offsets. The controller contributes route, queue, dispatch and verification timings where available. Values overlap. A cancelled pause can produce a failed ticket without a committed turn. `POST /api/receipts` counts unresolved send claims. These endpoints omit audio, recognized text, recipients and screenshots.

### Application resolution

On launch the controller opens the Codex thread without submitting a synthetic prompt. The first generation belongs to the user. For `iphone.open`, send `{"op":"open","app":"Clock"}`. The legacy `arg` field still works. The [resolver](src/apps.rs) uses verified device entries and built-in profiles, reloads changed cache and alias files, and rejects conflicting targets. `iphone.apps` returns parallel `apps` and `bundle_ids` arrays. A successful launch includes the observed bundle ID. Acknowledgment, first observation in the active app list and exclusive foreground verification are distinct milestones. A transition with two active bundles cannot release a dependent tap. Speech similarity only supplies hints to the model.

Run `python3 scripts/index-apps.py` to merge verified installed labels with the iPhone Use catalog and an optional local JSON dictionary mapping display names to translated names (`~/.config/sidehand/translations.json`). The resulting index is scoped to the device, bundle and verified display label. Refresh after installing apps. The resolver discards contained matches and leaves multiple independent targets to the planner.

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
| `youtube` | [Browser adapter](native/YouTube.swift) resolves a named video ID from the current results, opens it in the same browser and checks the destination and scroll movement. The [caption reader](src/video.rs) matches the video ID before and after fetching subtitles and caches the last track by ID and language. A base language such as `en` accepts a regional track such as `en-US` when the exact track is missing. |
| `together` | Runs independent `computer` and `iphone` operations concurrently with `tokio::join!`. |
| `pause_listening` | Signals the native client to stop listening. |
| `find`, `check` | Fetch a live observation and optionally match a literal string in it. Semantic interpretation belongs to the caller. |
| `act` | Schedule device operations by dependency and return receipts in request order. Unverified dependencies block only their descendants. |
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
| `/api/warm/context` | Prepare device context without warming the offline recognizer. |
| `/api/live/single/{turn}/{id}` | Hold the recording without polling offline ASR until an explicit fallback. |
| `/api/live/prepare/{turn}/{id}` | Hold the audio candidate and decode a fallback while the cloud transcript settles. |
| `/api/live/agree/{turn}/{id}` | Compare a candidate with the local decode and check that a local plan is available. |
| `/api/live/final/{id}` | Release a matching ticket once. The original end route still supports cancellation and local fallback. |
| `/api/stop` | Interrupt the active turn and return the new epoch. |

**Trust boundary.** The [HTTP guard](src/web.rs) checks Host, Origin, and a custom header. Local processes can supply all three. Keep both services on loopback. JPEG frames remain local. Continuous voice with cloud transcription enabled sends speech audio and vocabulary hints to OpenAI. Confirmed transcripts, app names, and requested tool results can reach ChatGPT, including page text, OCR output, and captions. Tools can modify real accounts.

### MCP over stdio

To expose the running app to an external [Codex client](https://developers.openai.com/codex/mcp/), run these commands **in the checkout**. Skip this step if you only use the menu bar app.

```sh
codex mcp add tapacross -- python3 "$PWD/scripts/tapacross-mcp.py"
codex mcp get tapacross
```

Reconnect your client and check that `tools/list` includes `tapacross_computer`. Try it with `{"op":"front"}` to read the foreground app. `codex mcp remove tapacross` removes the registration. For other stdio hosts, replace the example path below with the absolute path to the checkout.

```json
{
  "mcpServers": {
    "tapacross": {
      "command": "python3",
      "args": ["/absolute/path/to/tapacross/scripts/tapacross-mcp.py"]
    }
  }
}
```

Run `python3 scripts/tapacross-mcp.py` from a trusted MCP host with the controller running. The bridge exports the live registry with a `tapacross_` prefix plus `observe`, `run_task`, `tasks`, `task_status`, `point`, `decide`, `stop`, `set_mode` and `device`. Point places a visual marker. Decide returns literal matches and the underlying observation. Stop interrupts the controller, including other jobs. A transport timeout leaves execution uncertain. Recheck before retrying a write.

## Latency

### Physical device replay, 0.10.0 build 29

[Per-trial data](benchmarks/realtime-0100.json) covers an active controller, synthetic Mandarin paced in 32 ms blocks, local SenseVoice, Qwen3 and one iPhone over USB. All times below start at the last voiced frame. The final column reports the slowest observation. These samples are too small to estimate tail latency reliably.

| Milestone | Verified targets | Median (ms) | Max (ms) |
| --- | ---: | ---: | ---: |
| Launch request dispatched | 4/4 | 335.5 | 428 |
| First sampled screen change | 4/4 | 522 | 566 |
| Exclusive foreground confirmed | 4/4 | 1,173 | 1,270 |
| Correct recipient and empty editor | 5/5 | 862 | 1,023 |
| Exact generated draft read back | 5/5 | 1,674 | 1,817 |

Each launch started from Clock. The median frame gap around a launch transition was 87.5 ms. A changed frame can be an animation. Draft trials alternated the first and second comments in the offline fixture. The timings exclude microphone capture, playback readiness and public delivery. Visual-only comment sheets still need separate validation. A previous run reached a recipient placeholder but could not verify the inserted text. Build 27 data is retained separately in the same file.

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

[Real-time actions across apps](docs/realtime-actions.md) tracks design goals, including incremental observation and recovery work that remains open.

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

Run the [English surface check](tests/english.py) from the repository root. It covers the main UI, settings, documentation, prompt pairs and the [legacy speech glossary](benchmarks/legacy/README.md). Device labels and captured speech stay in their source languages. The early [native controller](docs/sidehand.md), [voice tests](docs/voice-context.md) and [live agent](docs/live.md) notes document older behavior.

```sh
python3 tests/english.py
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
swiftc native/Audio.swift tests/main.swift -o target/gatecheck
target/gatecheck
swiftc native/LiveTranscription.swift tests/Live.swift -o target/livecheck
target/livecheck
swiftc native/Canvas.swift tests/Pages.swift -o target/pagecheck
target/pagecheck
```

Run `python3 tests/late-foreground.py` after a release build to simulate a delayed transition and a lost activation acknowledgment with isolated local stubs. Both cases must issue exactly one activation request. With a running nine-slot server, set `SIDEHAND_LIVE_SOCKET` to its socket path and run `cargo test --locked live::tests::real_ -- --ignored --test-threads=1` for the model regression suite.

For the [offline reply test](tests/phone/ThreadLab.swift), set `DEV_PROFILE`, `DEV_TEAM` and `DEV_SIGN` for a test device. Build with `bash tests/phone/build.sh`, install `target/threadlab/ThreadLab.app` on that device and open it. With the controller running and the same socket configured, run `cargo test --locked thread_lab -- --ignored --test-threads=1`. The test checks the foreground bundle, generates a draft, rejects a changed payload, submits once to an in-memory list, rejects replay and checks row identity after reordering. It cannot measure public delivery. Use `cargo test --locked installed_label_audit -- --ignored --nocapture` to inspect installed labels without opening each app.

The optional integration tests require the dependencies installed above. The speech fixtures use FFmpeg and the macOS Tingting voice. The Chrome test brings a temporary profile to the foreground and checks that inactive tabs and input values stay out of the page snapshot.

```sh
~/.cache/sidehand/asr/bin/python -B tests/speech.py
NODE_PATH="$HOME/.cache/sidehand/node_modules" node tests/page.cjs
```

For a live device check, start the app, put Clock in the foreground on an unlocked test iPhone, and run `python3 scripts/bench.py`. It changes Clock tabs, interrupts a model turn, and consumes model quota. The fixture asserts a specific tool sequence, so a different valid plan can fail the test.

[MIT license](LICENSE) | [Dependencies and attribution](NOTICE.md)
