# Early device traces

The files in [zh](zh) preserve original Mandarin speech, including recognition errors, as recorded. Each JSONL line is one observation. Plain JSON files hold single runs or related events.

[English glosses](glossary.json) cover both commands and recognizer output. Odd wording is intentional where a recognizer produced a fragment or a homophone. Treat these as reading aids only. Scoring the translated strings would collapse distinct input and output pairs.

To inspect a trace in English from the repository root, run the following with jq.

```sh
jq -c --slurpfile terms benchmarks/legacy/glossary.json \
  'walk(if type == "string" then ($terms[0][.] // .) else . end)' \
  benchmarks/legacy/zh/voice-asr.jsonl
```
