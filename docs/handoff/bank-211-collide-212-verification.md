# RE-BANK-211 + RE-COLLIDE-212 at d83220eaf

**BANK-211** at `d83220eafb619522062daeedef839695f74e1866` tree
`481a45ef7ccb4bf73b2afb41fa1c3d7de20ce051` (exact) — all green, no diagnostics:
lib user_bank 4/4, bin studio user_bank 1/1, browser::tests::forge_mode 1/1,
output:: 5/5.

**COLLIDE-212 independent probe PASS** (real controller, scratch, branch
untouched):

- Same display name "Twin" with distinct content: neither admitted (0 presets),
  both files listed as duplicate Forge identity — never silently one.
- Portable JSON decode independent: captured values decode exactly
  (osc1.pos 0.75, filter1.resonance 0.42) into the assigned patch.
- Bank content removed after scan: the scanned snapshot still assigns;
  exactly one undo step; undo restores bitwise (Arc::ptr_eq).
- Conflicting macro-destination fixture: rejected, but note — my synthetic
  construction hit the route-slot uniqueness guard first
  (`route[1].slot: duplicate`); the scan-level guard prevents the conflict
  from ever materializing. The specific "Macro N needs conflicting values"
  branch is covered in-product, not independently re-exercised here.
