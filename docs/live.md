# Live agent, version 0.5.2

This note records the transition from a local command vocabulary to a conversation with tools. For current installation and cloud audio settings see the [README](../README.md).

Control–Option–Space revealed the input bar. The microphone started continuous listening. A request to show the iPhone could be followed by “Which tabs are at the bottom?” and “Switch to Stopwatch without starting it.” The planner received recent turns and the foreground app on each device. The phone supplied the actual tab labels. The planner could answer, request a read or schedule independent actions. Rust validated tool arguments.

Stop closed the microphone and mirror and interrupted pending work. A dispatched tap could still land. The menu exposed the latest response and a new conversation action. Resetting conversation state left the isolated browser session intact.

## Surfaces and data flow

The Mac adapter used Accessibility. From 0.4.1 it could read the active browser tab's title, body and links while skipping form values. The isolated Chrome session had different tabs. The USB phone used WebDriverAgent and local OCR. Its mirror was view-only. In this historical configuration raw microphone audio and frames stayed local. Confirmed text, application names and tool results could reach the remote model. Nearby speech could trigger actions.

The YouTube adapter used the existing browser and public captions via yt-dlp. It checked video identity before and after fetching subtitles. A timestamped summary opened in the reader. Browsing comments required the foreground browser. On a phone, verify the feed transition, inspect the visible comment and review the draft recipient before any public action. Ambiguous labels and overlays can prevent reliable targeting.

## Traces

A version 0.5.1 synthetic phone swipe took 104 ms to transcribe. The first tool request arrived around 6.1 s, the gesture took 587 ms and the turn took 12.6 s. Model and network waits dominated this example.

In version 0.4 a paced synthetic utterance asked for the phone mirror. A warm ChatGPT session requested the window at 2.43 s and completed at 3.82 s after the last syllable. The 1.51 s tool decision and 130 ms phone read are included. The first rendered frame was not timed. Neither test used a physical microphone. A content-free greeting warmed the session. Priority service can consume additional quota.

[Freefall's tool loop](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/live/agent.py#L392-L411) illustrates matching requests to receipts by ID. Resuming speech cancels provisional recognition. Long turns span multiple recognition windows before commit. The manual single-utterance option retained a separate recording limit of approximately 16 seconds.
