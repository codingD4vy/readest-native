# PDF reflow audit

From the repository root, choose a local PDF and an inclusive range of **1-based PDF page numbers**. Include one page on either side of the chapter when possible. Joined paragraphs can move into adjacent pages.

```sh
cargo run --release -p readest-core --example reflow_audit -- chapter.pdf 12 32 > audit.jsonl
```

This runs Fast with automatic math and popup notes. To also request High Accuracy, append the directory containing `Models/PP-DocLayoutV4.onnx` after the last page number. Use the same ONNX Runtime setup as the reader. The audit checks for local weights and never downloads them. The virtual EPUB can fall back to Fast if detection fails, so the quality field identifies the requested mode.

The report contains one JSON object per page per mode. It omits filenames, source text and spoken sentences. Keep the range and settings fixed when comparing revisions. To list pages for review, run `jq 'select(.flags | length > 0)' audit.jsonl`.

- **Coverage** samples non-overlapping 40-letter fragments from the native PDF selection text. It ignores case, punctuation, numbers and spacing, normalizes Unicode compatibility forms and skips fragments repeated in the source. Each sample is sought anywhere in the range's EPUB body text, including popup notes and selectable layers on printed images. `matched / sampled` estimates coverage. Zero samples give no evidence. `low_coverage` means fewer than 75% matched across at least five samples.
- **Duplicate and order** flag source fragments found more than once and uniquely matched fragments that precede the previous unique match. The report attributes these to the source page. Check columns, note placement, removed running heads and the range edges before treating differences as defects.
- **Note targets** count generated popup notes. `note_target` flags missing, duplicate or orphaned local reference/target IDs. Notes deliberately kept inline are outside this check.
- **Speech** counts Clean Read Aloud sentences in width order, 390 then 704 pixels. `speech_width` means an exact sentence or sequence difference. `silent` means the phone produced no sentences despite at least 40 EPUB letters. Skipped notes or furniture can explain silence. The audit checks the input to speech synthesis and does not play audio.
- **Math** counts distinct protected inline formula crops. `vs_fast` compares crop IDs and spoken sentences on the same spine page. Moving or resizing a crop can count as a removal and an addition. Larger printed regions can include equations, figures, tables or scans. Inspect them visually to verify fidelity.

Flags invite review and leave the exit status successful. Invalid inputs, unreadable sections and layout failures return an error. To run the synthetic fragment check, use `cargo test -p readest-core --example reflow_audit`.
