# RE-ABORT-158 — multi-operation apply with invalid final action

Pin `e14d8409b0120b88ada696e9ec5b97d485eac4b4`. Real CLI runs against a
`new-song` project. **PASS.**

- Recipe: two valid forge actions then a final invalid control.
  Result: exit 64, error JSON `invalid_action` index 2 verbatim
  **"set.no.such.control: unsupported control"**.
- **Zero side effects**: no output file, no forge sidecar directory, no new
  entries in the project directory at all (verified on a clean copy);
  original project sha256 unchanged; pre-existing sentinel output path
  untouched.
- Valid control recipe succeeds: exit 0, output written in same directory
  (cross-directory output refused verbatim "use the same directory to
  preserve relative media paths"), revision chain intact.
