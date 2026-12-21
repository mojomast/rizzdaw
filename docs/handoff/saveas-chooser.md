# RE-CHOOSER-82 — Save As chooser path

Queue item RE-CHOOSER-82. Result: **PASS 7/7 mirror + 13/13 actual
consumer**. Mirror `docs/handoff/check_saveas_chooser.py`; evidence in
`docs/evidence/saveas-chooser.json`.

Mirror findings: preview_song.rizz resolves exactly; repeats target the
identical confirmed path (no silent dedup rename); missing extension
appended but never doubled; cancel produces no path and no write;
whitespace-only input cannot create a bare `.rizz`.

Actual consumer: `cargo test --locked -j 4 --lib save` at the LX-NOTES-90
pin — 13/13 pass including save_checks_external_media_before_marking_clean
and dirty_interval_coalesces_and_save_as_scopes_offers.
