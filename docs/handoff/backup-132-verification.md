# RE-BACKUP-132 — recovery checkpoint carries direct pattern + slot + dirty edit

Queue item at `22c93038f259896e3110189e815e0c7b64fa8b74`, actual-controller
scratch test inside the real Recovery worker harness (branch untouched).
Result: **PASS.**

Direct forge instrument (Ballast) + note added (dirty edit), checkpoint
forced through the real write worker: the recovery copy opens with the
slot patch exact, the direct pattern present ((start 240, key 64) exact),
and the original project file bytes are bitwise unchanged — the checkpoint
is a separate generation-scoped file, never a replacement of the original
or the recent pointer.
