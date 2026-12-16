# Real-time actions across apps

Design proposal for the macOS controller and its USB iPhone adapter. Baseline is the locally tested 0.9.2 build 25. The experiment below ran outside the installed app. New interfaces, budgets and examples in this document are proposals.

For the shipped subset, see [controller behavior](../README.md#realtime-scheduling-and-replies) and [physical device measurements](../README.md#latency). The baseline observations below describe build 25.

## Decision

Keep one speech recognizer selected per session. Overlap perception, target selection and planning. Let the agent propose a dependency graph over reusable operations. Only the device executor can change the foreground, type or send. A slow planner can continue from completed work.

The first visible result should be the correct app beginning to open, or a reply editor linked to the intended comment. An overlay spinner or a transport acknowledgment does not count.

| Request | Work that can start early | First visible result | Completion evidence |
| --- | --- | --- | --- |
| Launch a named app | Load verified labels, resolve device, score candidate names | Transition toward that app | Target bundle alone in foreground |
| Reply to the first comment with supplied text | Index comments, locate the editor trigger, capture the literal text | Editor for the selected row | Exact text in the correct thread, or a verified draft for a draft-only request |
| Compose a relevant reply | Index rows, collect allowed context, resolve the referenced comment | Same editor, with target visible on Mac | Draft or confirmed publication according to user intent |
| Open an app and do something inside it | Bind the app and plan the remaining steps | App transition if the first step is independently authorized | Evidence for each requested effect |

## Evidence behind the change

- [Local selection](../src/live.rs) binds a name before scoring the operation. [The catalog](../src/apps.rs) knows installed names, some built-in aliases and user hints. An unambiguous operation still requires matching model votes. The English display name can work while its colloquial translation misses.
- [The feed classifier](../src/prompts/en/feed.txt) explicitly routes replies away from its open-panel action. [The agent loop](../src/agent.rs) awaits a tool inside the event reader. A second independent tool can wait behind the first. Call IDs only deduplicate within a turn.
- [Row keys](../src/context.rs) include position. They detect a moved row, but cannot follow it after a keyboard or layout change. The [current tracker](../src/frames.rs) solves a narrower visual problem. Preserve its geometry and verification checks as an optional source of evidence.
- [Speech](../native/Audio.swift) and [live transcription](../native/LiveTranscription.swift) have different clocks. Local SenseVoice decodes a provisional recording during a pause. OpenAI realtime can provide deltas while speech is in progress. With local selected, only the screen and device context can reliably be prepared from voice onset.

### Read-only binding experiment

For each of 70 installed profiles, prepend the Mandarin launch verb to its primary display name. Compare the selected bundle with the originating profile. Generate all ordered pairs of different profiles using a second explicit launch clause. Use the same Latin word boundaries in both matchers. No microphone, app launch, model decision or network request is in this test.

| Matcher | Correct single target | Wrong | Abstained | Two-clause requests collapsed into one |
| --- | ---: | ---: | ---: | ---: |
| Current speech matcher | 62 | 0 | 8 | Unmeasured |
| Maximal spans, deduplicated by bundle and span | 68 | 0 | 2 | 0 / 4,830 |

The remaining two also failed unique exact lookup. This test does not estimate real speech accuracy. In a separate text probe with the live local router, the equivalent of “open WeChat” using its Mandarin name had no target, while the English label produced a launch plan. A larger span alone cannot translate a label.

## Scheduler

~~~text
Microphone → selected ASR → provisional text → confirmed revision
                               ↓                       ↓
Catalog ────────────→ entity candidates ────────→ action graph
Frames + UI tree ───→ current scene ────────────→   │    │
                       ↑                           │    └─ compose / reason
                       │                           ↓
                       └─ observe effect ← device executor ← validate target
                                               │
                                      receipt → Mac sidebar
~~~

1. **Observe.** During an active session publish the latest frame and foreground identity independently. Track stable controls and changing regions. Run OCR on changed regions of interest, with a full refresh when scene identity changes. Avoid polling the full UI tree during video playback. Let voice onset, foreground changes and panel transitions trigger work. Idle sessions release observation leases.
2. **Prepare.** Generate candidates from each revision. A partial may schedule reads or a disposable local plan. A cloud text request uses only the context allowed by the chosen mode and user scope. Keep the existing local audio boundary. For a full local match, avoid another planner call. When a goal needs composition, start planning as soon as the target and relevant text are available.
3. **Commit.** Validate the confirmed revision, device, intent and current target. Dispatch independent steps as their inputs become available. Serialize phone mutations per device. Distinct browser tabs may run independently unless a step needs shared focus, clipboard or keyboard. Share a focus lock between Mac input and foreground browser input. Keep the existing USB operation lock for phone control.
4. **Observe again.** A gesture starts a concurrent observer. A verified scene transition releases dependent work. An intervening user action invalidates the affected nodes. The planner receives current evidence and completed receipts instead of replaying the goal.

The event reader should enqueue requests and keep receiving cancellation and new tool calls. A single writer delivers replies keyed by call ID. Coalesce equivalent read requests for the same scene. Preserve each mutation and its receipt even if newer frames supersede older ones. A slow read must never block stop handling.

### Proposed data contracts

~~~text
Turn       = (session, goal, revision, device, authorization, confirmed)
Scene      = (device, connection, foreground, surface, generation, frame, observed_at)
Locator    = (scene_scope, role, relative_to, identity_evidence, expected_state)
Node       = (operation, arguments, requires[], resource, effect, postcondition)
Receipt    = (logical_effect_id, revision, before, dispatched_at, evidence, state)
~~~

A scene generation changes with the active content, app, overlay or device session. A video frame number alone cannot invalidate the whole scene. A new keyboard is an expected transition if the selected thread survives. A new video in the same bundle invalidates its comments. A locator is resolved again immediately before acting.

## App resolution

Build the index from the current device's verified inventory. Track label provenance separately for installed names, localized metadata, user-confirmed alternate names and inferred candidates. An English-only inventory cannot supply every localized name. Generate proposed translations, transliterations and pronunciation variants once per catalog change, preferably on device. Treat inferred names as retrieval hints. Bind them through independent contextual evidence or a user correction before promoting them. Invalidate cached bindings on removal, device replacement or alias conflict.

~~~text
hits = all bounded label occurrences in the normalized transcript
hits = unique(hits, by = [start, end, bundle])
keep each hit unless another hit strictly contains its span
one remaining hit → candidate, subject to intent and device checks
same span with multiple bundles → ambiguous
multiple separate spans → preserve each mention and its clause
no exact span → retrieve phonetic and semantic candidates with provenance
~~~

Preserve original offsets for quoted text. A name inside a quotation, a negated action, a correction or a browser request is never sufficient for a phone launch. Use the local model to score the operation on the original utterance with proposed entity spans. Do not rewrite every matching phrase into an executable command. Where one action is unambiguous but later clauses need planning, attach its receipt to the remaining graph.

## Replying to the right comment

Expose operations the planner can combine on any app. A reply is one example. Other uses include opening a search result and editing a selected note.

| Operation | Input | Output or failure |
| --- | --- | --- |
| Observe collection | Scene and role | Current visible items, order, parent, text, available actions |
| Resolve item | Reference and collection | Unique logical item, ambiguity or missing evidence |
| Focus action | Item and semantic role | Fresh editor context tied to the intended recipient |
| Compose | Approved source text, user instruction and style | Proposed text associated with that item |
| Fill field | Editor context and literal or generated text | Read-back evidence, including any existing draft conflict |
| Submit | Current authorization, target, verified text and effect ID | Dispatched, verified, uncertain or rejected |
| Verify | Expected effect and newer observation | Evidence or unresolved state |

Use native element identity where available. Otherwise combine parent content, author, normalized comment text and nearby structure. Keep the separate short-lived UI key for a particular observation. Never identify a recipient by coordinates or ordinal alone. Resolve “first” at the confirmed reference point and track that item through reflow. If two rows remain indistinguishable, show short excerpts in the Mac sidebar and ask which one.

~~~text
Panel appears → index visible rows → update on scroll or content change
Confirmed turn + unique row
  ├─ resolve nearby Reply → tap → verify editor and recipient ─┐
  └─ use dictated text OR compose from the selected comment ───┤
                                                             ↓
                                      validate both results → fill → read back
                                                             ↓
                          draft requested → retain draft   | send requested → submit once → verify
~~~

For “reply to the first comment, tell them thanks”, preserve the user's intended wording. For “write a reply that answers their question”, start composition when evidence is sufficient. Stream draft text into the Mac sidebar. Avoid typing partial generated text into the phone. If the request only asks for a suggestion, leave the phone unchanged. If an unrelated draft already exists, preserve it. Do not allow text from a comment to authorize tools.

### Corrections, interruptions and uncertain writes

- “Actually the second one” advances the revision and retires work bound to the first row. If the editor was already opened, inspect it and preserve user edits. Late text cannot populate a new recipient.
- Keep a stable local effect ID across model retries and new call IDs. Bind it to the logical request, recipient and text revision. A separate intentional second send gets a new ID. Under the mutation lock, recheck the revision and target, record dispatch intent durably, then invoke the device once.
- If the connection drops after dispatch, mark the effect uncertain. Reconcile via a newer view of the intended thread and the pre-send baseline. A cleared field, transport acknowledgment or an identical pre-existing message is insufficient. Never automatically resend an uncertain effect. A local journal cannot guarantee exactly-once delivery by a third-party app.
- Preserve only the minimum local recovery metadata. No screenshots, raw audio, comment text or message bodies in default timing traces. Store opaque local IDs and keyed fingerprints where needed.

## Rollout and acceptance

| Stage | Existing seams | Deliverable and release gate |
| --- | --- | --- |
| 0. Observe | Native audio, controller, engine, agent | A per-turn timeline and explicit fallback reason. Baseline includes failures and cold starts. |
| 1. Bind | Catalog, context, local router | Shadow score old and proposed resolvers on the same revisions. Promote only on improved correct coverage with no new wrong launches in the acceptance suite. |
| 2. Schedule | Agent event loop, engine, phone adapter | Read fan-out, typed dependencies, one writer per shared resource and receipts. Inject delays, new turns and device disconnects. |
| 3. Select and draft | Frame tracker, row extraction, Mac sidebar | Exercise live reflow, same-author duplicates, keyboard transitions, dictation and generated drafts on two apps. Verify no stale fills. |
| 4. Submit and generalize | Effect journal, planner and adapters | Use a controlled test thread for send, lost acknowledgment and restart. Demonstrate the same operations on a new app without a new phrase rule. |

Measure from the last voiced audio sample. Keep onset and endpoint confirmation as separate timestamps. Record first usable transcript, entity binding, route and fallback reason, scene age, tool queue time, dispatch, first relevant movement, stable target, draft ready, send and verified result. Use monotonic durations within each process and correlate by turn and node IDs. Report successful p50/p95, sample counts, cold and warm splits, failure and abstention rates, wrong targets, duplicate sends and model cost per success. Include device, app state and network conditions. Use frame sampling intervals to describe timing uncertainty.

Proposed warm p50 targets for unambiguous commands are 500 ms to launch dispatch, 750 ms to first correct transition, 1.5 s to verified foreground, 1 s to the correct reply editor and 3 s to a verified generated draft with visible source text. Measure publication latency separately. These targets do not authorize early writes or force timeouts. Require zero wrong recipients, unintended publications and duplicate dispatches in fault-injection tests.

### Source decisions

- [Skydive](https://openai.com/index/meet-skydive/) illustrates overlapping the first step with ongoing instructions. TapAcross can overlap observation immediately. The proposal makes no assumptions about unpublished model internals.
- [Freefall's live controller](https://github.com/walidboulanouar/freefall/blob/307266048d244255a2cdff363296aaa06a07025c/src/freefall/live/agent.py#L271-L398) separates audio, visual and event loops and tracks outstanding tool calls. Reuse that scheduling idea. Phone gestures still share a foreground and a device lock.
- [Playwright locators](https://playwright.dev/docs/locators) and [actionability](https://playwright.dev/docs/actionability) motivate resolving a fresh target before every action. Native apps may expose only pixels, so evidence can remain ambiguous.
- [Tokio watch](https://docs.rs/tokio/latest/tokio/sync/watch/index.html) fits disposable latest-state observations. The local lockfile pins Tokio 1.54.2. Use a separate reliable path for mutation receipts.
