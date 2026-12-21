# RE-WET-186 / RE-WET-187 — Studio wet routing boundary

**WET-186** at `85fa31093f969527c2f7ca227a4e4b14c3e2ac57`: first diagnostic —
engine::monitor_tests 4+ failures, all in fixture setup: `compile` fails
`Validation: track: Invalid Forge MIDI clips, slot or project inputs` before
any assertion; all other groups green (forge_studio 18, forge_node 29,
audio 3, monitor 9, typing 1, midiin 7). Diagnosed direction: validation
reached `BoundSource::live_midi`/clip canonicalization, not routing logic.

**WET-187** at `3210bc9fa2d7a5397094f4ace04557317a161b7d` tree
`ed768585f3e5d93202d39388d56fac4b8694f5cc` — **all green, first try**:

- engine::monitor_tests 5/5 (was red at 186 — confirms fixture authoring,
  not product defect)
- engine::position_tests 4/4
- forge_studio:: 18/18, forge_node:: 29/29
- controller::audio:: 3/3, controller::monitor:: 10/10 (incl. new stopped
  bus drain)
- typing:: 1/1, midiin:: 7/7
