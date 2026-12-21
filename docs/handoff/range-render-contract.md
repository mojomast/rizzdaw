# RE-RANGE-111 — WAV range/destination/filename contract

Queue item RE-RANGE-111 at pin `0b91a25b01ec93a4d83bce4cce0e9ddd8d27798f`,
real `rizzdaw-cli render` consumer. Result: **PASS.**

Consumer-verified against the documented contract:

- `--range N` is a LENGTH in 4/4 bars: `--range 2` renders exactly 192000
  frames at 120 BPM/48 kHz; `--range 1` exactly 96000; full project 384000
- destination never overwritten: second render to the same filename fails
  with "Destination already exists. Choose a new WAV filename." — no
  partial write, original bytes untouched
- `--pcm24` writes 24-bit PCM: 96000 frames × 3 bytes × 2 ch + header
  (576068 bytes) vs float32 1536068 for the same length
- byte sizes match stereo exactly for both formats
