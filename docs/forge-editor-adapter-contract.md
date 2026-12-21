# Forge editor adapter contract

Status: active plugin-owned headless adapter contract. The plugin consumes
corrected Interface commit `9d94b55ba8bb29f84c408087e4ff136c84eb57bb` through
the exact `crates/rizz-vm` tree
`0baaa68b7e1a6de630c76c0cdf0e8c6b0b95717f`. That tree is additive over the
IF-ENV tree and includes the editor-local touch/audition contract. This
document defines the plugin-owned boundary only; it does not assign the shared
visual implementation to the plugin agent.

## Ownership boundary

The Shared Forge Interface Agent owns reusable visuals and interaction
components. RizzDAW owns native draft/Apply/Undo integration. The Forge VST3
adapter owns host parameter identity, host edit gestures, automation handoff,
session state, embedding, parenting, resize/DPI negotiation and UI/audio
thread safety.

There is one canonical Forge implementation. The editor must consume canonical
`rizz-dsp` descriptors, canonical patch JSON and semantic `rizz-vm` edits. It
must not copy parameter catalogs, preset JSON, DSP or wavetable data into the
plugin or editor.

## First control slice

The first shared control is `osc1.pos`:

- canonical key: `osc1.pos`
- descriptor: linear ratio, plain range 0…1, default 0
- stable VST3 host ID: `0x46470003`
- required round-trip fixture: plain/normalized value 0.62

The reusable control displays and edits semantic plain values using
`Descriptor::normalize`/`denormalize`. It must not know or derive the VST3 host
ID. The plugin adapter maps the stable canonical key to the stable host ID;
host IDs are never dense display indices.

## Scalar contract pin and stable host IDs

Interface pin `f17a2975` provides `ScalarControl`, `Gesture`,
`ScalarTransaction`, `ScalarGestureEnd`, `ControlSection`, canonical stepping
and linear knob-travel primitives in `rizz-vm::forge::control`, plus the
host-neutral envelope/filter direct-manipulation contracts. For Forge
linear/log continuous controls, `ScalarControl::normalized()` is already the
canonical normalized wire position. The VST3 adapter must consume that value
directly and must not reapply taper math, invent a second conversion or expose
dense descriptor indices.

## Host string conversion

`IEditController` string conversion is a host-boundary compatibility surface,
not a second editor parser. For the seven host-backed scalars the adapter first
uses canonical `rizz-vm::forge::control::readout`/`parse`: display strings
carry their descriptor units (`Hz`/`kHz`, `ms`/`s`, or unitless ratio text),
and unit-bearing input round-trips through the shared taper conversion. Bare
normalized decimal input remains accepted for VST3 host compatibility when it
is not already valid canonical plain input. Ratio controls additionally accept
percent input at this host boundary, and oscillator level controls accept
nonpositive amplitude decibels. Those compatibility forms are not canonical
exact-entry syntax and do not change shared patch or descriptor semantics.

The first plugin editor phase may expose only these host-backed scalar keys:

| Canonical key | VST3 host ID | Descriptor behavior |
|---|---:|---|
| `filter1.cutoff` | `0x46470001` | log frequency |
| `filter2.cutoff` | `0x46470002` | log frequency; audible when the patch enables filter 2 |
| `osc1.pos` | `0x46470003` | linear ratio |
| `osc2.pos` | `0x46470004` | linear ratio |
| `osc1.level` | `0x46470005` | linear ratio |
| `osc2.level` | `0x46470006` | linear ratio |
| `glide.time` | `0x46470007` | linear seconds |

`programs.factory` (`0x46470107`) is structural preset selection, not a scalar
gesture. Performance inputs (`performance.wheel`, `performance.pressure`,
`performance.bend`, sustain and voice actions) are adapter inputs rather than
patch scalar controls; they must not be represented as `ScalarTransaction`
patch edits merely to reuse the control implementation.

## `ScalarTransaction` to VST3 gesture mapping

For one host-backed scalar key, the plugin adapter performs this mapping:

```text
UI gesture start:
    tx = ScalarTransaction::begin(preview_draft, key)
    baseline = tx.control().normalized()
    host_begin_edit(key) -> beginEdit(host_id)

each accepted canonical change:
    changed = tx.change(preview_draft, Gesture)?
    if changed:
        value = tx.control().normalized()
        update controller parameter bank to value
        host_perform_edit(key, value) -> performEdit(host_id, value)

commit:
    host_end_edit(key) -> endEdit(host_id)

cancel:
    restore preview draft through tx.cancel(...)
    if the gesture had changed the host value:
        update controller parameter bank to baseline
        performEdit(host_id, baseline)
    endEdit(host_id)
```

VST3 has no cancellation callback. Cancellation is therefore represented as an
explicit restoration `performEdit` before `endEdit`. `commit` and `cancel` do
not create a second parameter gesture. If no `IComponentHandler` exists, the
local controller value may still change but the binding returns/reports that
host notification was unavailable; it must not treat the edit as recorded host
automation.

`Gesture::SetPosition`, `SetPlain`, `Step`, `Reset` and `Type` are canonical
input forms, not separate host parameter IDs. The shared control owns their
wire conversion, clamping, text parsing, discrete behavior and accessibility
step size. The plugin adapter sees only the resulting normalized scalar and the
stable canonical key.

The revision captured when the transaction opens describes a parameter
generation, not merely a numeric value. Patch-container import, host session
replacement and factory preset replacement retire every host-backed scalar
generation even when the replacement's effective value exactly matches the
canonical `Reset` target. Input or commit retained from the older generation
must reject without a stale `performEdit` or baseline restoration; the
replacement value remains authoritative, while `endEdit` still balances the
original `beginEdit` so host automation recording is not stranded.

## Transactional exact entry

Host-backed playable rotaries and enabled continuous structural scalar
rotaries expose exact typed input as an adapter-owned editing overlay in the
canonical readout rectangle. Unmodified Enter while a supported rotary is
keyboard-focused opens the transaction; a Control/Command click is an
exact-entry activation only inside that canonical readout and otherwise
remains host-reserved. Opening exact input begins one ordinary scalar
transaction before any mutation; for host-backed keys that is the balanced
host transaction described above, while structural lanes keep the local-draft
transaction boundary described below.

Only explicit Enter commits. The typed text is passed through canonical
`parse`/`Gesture::Type` handling in the already-open `ScalarTransaction`.
Malformed input is nonmutating, leaves that same transaction open for retry,
and displays transient adapter-local parse feedback; editing the text clears
that feedback. A valid correction commits and closes, including a correction
that resolves to the unchanged underlying value. Confirming the unedited
opening text is a cancellation so rounded display text never quantizes the
stored value. Transient parse feedback is clipped inside the readout rectangle
rather than drawn over the caption or section text beneath it.

For `filter1.cutoff` and `filter2.cutoff`, canonical typed input additionally
accepts the shared note-name-plus-signed-cents grammar consumed from
IF-CUTOFFENTRY-69: an explicit nonnegative octave is required, ASCII/Unicode
sharps and flats normalize to canonical sharp spelling, cross-octave spellings
are normalized rather than reinterpreted, and signed decimal cents may use a
point or comma with or without the `ct`/`c` suffix. Ambiguous octave-less
notes, malformed signs and out-of-range pitches reject before mutation without
clamping. Numeric and unit-suffixed frequency input remains unchanged. A valid
note commit uses the same single host-backed cutoff transaction as numeric
input: no new automation ID, structural patch replacement or extra gesture.
Cancellation and stale-host replacement therefore keep the ordinary scalar
semantics, including exact sparse representation restoration and a balanced
`endEdit` without stale writeback.

For `osc1.detune` and `osc2.detune`, canonical typed input uses the shared
signed pitch grammar consumed from input E: composite semitone/cent text such
as `+0st25.00ct`, decimal semitones such as `0.5 st`, cent units or bare cent
numbers, with decimal commas accepted. One leading sign applies to the whole
composite; signed component pieces, cent remainders of one semitone or more,
ambiguous grouping-shaped standalone amounts such as `1,000 cents`, malformed
text and values outside the canonical nonnegative detune range reject before
mutation. Detune and unison-lane pitch readouts use the same canonical
composite format; the signed zero semitone component preserves sign for small
negative lane offsets. Spoken accessibility expands the compact units into
semitone/cent words. Detune is a
structural oscillator lane with no host automation ID: each accepted exact
commit is one atomic local patch transaction with one
`restartComponent(kParamValuesChanged)` dirty notification and no
begin/perform/end host automation gesture.

Escape cancels an active edit. Focus loss, clicking outside the edit or Tab
focus movement before confirmation also cancel without committing; Tab then
continues the canonical cyclic rotary traversal. While editing, character
input insertion plus Backspace/Delete and Left/Right/Home/End cursor movement
are scoped to the edit. Delete or Home reset the rotary only when no exact
edit is active. Escape with no active edit remains unhandled so the host outer
focus chain can leave the surface. Host-reserved Control/Alt/Command chords
cancel any unconfirmed edit and remain host-owned. A structural patch
replacement supersedes an uncommitted exact transaction: the next adapter
visual reconciliation, including a resize or timer repaint after the
replacement, closes that stale transaction without committing or restoring
its draft over the replacement, returns native keyboard focus to the parent,
keeps the originating control as the adapter focus lane, and closes the
already-open host gesture exactly once.

## Preview and publication separation

The editor `Draft` used for host-backed scalar interaction is an editor-local
preview model. For the seven host-backed keys above, a scalar edit is not a
structural patch rewrite and must not be serialized back into `patch_json` just
because the preview draft changed. VST3 session state remains self-contained
patch JSON plus the stable host parameter array; the parameter array is the
authoritative current value for those keys.

Preset selection is different: it is a structural replacement of the complete
canonical patch and matching parameter bank. It prepares off the audio callback,
publishes atomically at the next render boundary and emits one
`restartComponent(kParamValuesChanged)` rather than per-parameter edits.

Most structural patch editing (for example routing fields) remains outside
the current embedding phase. Independent ENV1/ENV2/ENV3 ADSR target
sections, the cohesive filter-response sections,
cohesive oscillator-source sections, cohesive LFO sections and cohesive
modulation-matrix sections are deliberate local structural exceptions. For the
selected envelope, the seven continuous ADSR/bend lanes, the
DSP-backed retrigger choice and the scoped envelope reset control, plus filter resonance, filter mode, cascade,
negative-feedback lanes, oscillator table, warp mode, warp amount, unison,
detune, curve, spread, blend and random lanes, plus the LFO shape, sync,
origin, global, bipolar, free-rate, fine, phase, delay, fade, width and
step-count lanes, matrix source/via/destination choice fields, matrix
add/remove topology and matrix depth lanes use canonical draft semantics and
then commit by preparing and publishing one complete replacement patch;
continuous lanes use ordinary `ScalarTransaction` gestures, while choices
apply exact supplied wire values.
Ordinary structural publication
preserves the current seven host-backed parameter values, does not create
host parameter IDs and does not emit `IComponentHandler` begin/perform/end
automation gestures. Because those lanes have no automation IDs, a successful
commit instead emits one `restartComponent(kParamValuesChanged)`
dirty/refresh notification, the same batch signal used for factory selection.
Cancellation restores the transaction draft without publication.

Oscillator position and level remain host-backed scalar parameters. Rotary
input and direct waveform-preview drags therefore retain the canonical
host-automation sequence for those keys even though they appear inside the
cohesive oscillator section. A direct preview drag edits only the owning
`oscN.pos`; cancellation restores the exact opening host-backed
representation. Unison is a discrete integer structural stepper rather than a
continuous rotary: the upper/lower zones step exactly one voice, a center
click only focuses, and a rapid center double-click resets canonically.

Each oscillator section also mounts the shared unison-stack presentation from
`OscillatorSectionView::stack`. The supplied bounds, plot and lane centers are
section-relative logical points, so the adapter translates them only by the
section origin while drawing the whole section. Horizontal position represents
canonical stereo spread and vertical position signed tuning on the fixed
±1-semitone scale, with positive tuning upward; both are base patch values
before time-varying modulation. Lane tuning chrome uses the same compact
signed semitone/cent readout as exact entry, and the shared accessibility text
expands it into words. Lane radius follows the supplied display gain, one
lane remains centered at canonical unity gain even at full blend, and zero
detune vertically centers lanes without collapsing distinct stereo positions.
The lane-count and axis text are presentation chrome only: stack points are not
hit targets, focus stops, editors, host parameters, patch inference or DSP.
Resizing between expanded and compact geometry may repaint those points but
must not mutate the canonical patch or audio semantics.

Independent filter cutoff rotary and frequency-ruler input remains host-backed
automation with the canonical begin/perform/end sequence. Frequency-ruler
termination uses the shared rollback transaction: host-routed Escape, capture
loss and focus loss take the same cancellation path, rollback inspection is
read-only, exact-reversal commit remains the shared semantic no-op, and a
changed cancellation restores the opening host value before `endEdit`. Host
automation supplies the effective cutoff overlay without requiring sparse patch
JSON to materialize `filterN.cutoff`; rollback therefore must not write an
implicit opening default back as an explicit patch override. Incoming host
replacement makes the open ruler gesture stale. Further input, commit and
cancellation reject nonmutatingly, the newer host value wins, and the host
gesture is still ended exactly once. Keyboard routing is strict: unshifted
Up/Down commit one-semitone normalized-axis pitch steps, Shift+any arrow
commits a one-octave normalized-axis pitch step, and unshifted Left/Right
remain one-cent fine movement. Pitch steps preserve the opening cents offset,
accept exact endpoint landings, and evaluate shared endpoint overflow before
`beginEdit`; overflow therefore emits no host gesture, mutates nothing, and is
painted as a visible nonmutating refusal until later valid input clears it.
Ctrl/Alt/Command arrows remain host-reserved and do not move cutoff. Direct
frequency-response graph input is
the one deliberate mixed-lane exception: `FilterDrag` is atomic across cutoff
and resonance, so the adapter must not split it into cutoff host automation
plus a separate resonance replacement. A changed direct-drag commit publishes
one complete local structural replacement, carries the committed cutoff into
the host-visible parameter bank without begin/perform/end automation, and emits
the same dirty/refresh restart. A no-op commit or cancellation publishes
nothing. Other structural controls remain read-only or preset-driven until
their transition contract is reviewed; no partial mutation outside these lane
sets is permitted. The host-neutral `EnvelopeDrag` contract remains shared
mechanics for a later direct-manipulation phase; it does not by itself
authorize graph gestures in the plugin shell.

The filter status row also mounts the shared linked two-filter transpose span
from input J. The shared view owns the signed interval, admissible joint
semitone bounds, inactive/unavailable state and accessibility text; the host
does not rederive those bounds. Vertical wheel input over the mounted row
commits one semitone (or one tenth with Shift), and horizontal drag captures
the opening normalized cutoff wires and commits the resulting joint transpose
on release. Capture itself writes nothing. At commit the adapter recomputes
the shared `filter_linked_transpose_edit` result, revalidates both normalized
cutoff wires and both host-write generations, and rejects stale host
automation before either write. A successful commit opens both existing
cutoff host gestures before either `performEdit`, writes filter 1 then filter
2, and closes the gestures in reverse order. Endpoint overflow and invalid
input are rejected before any host gesture. This is host automation on the
existing `filter1.cutoff` and `filter2.cutoff` IDs only: it adds no parameter
ID, structural patch rewrite or DSP fork.

## Editor-local audition playback

The Audition page is host opt-in: it is exposed only because this adapter
routes canonical audition requests into real Forge voice playback. A host or
embedding path that cannot drain and route those requests must not present
silent audition controls. The page consumes `audition_touch_view` geometry,
labels, compact wrapping and focus order without importing the reference UI.
Key/velocity selection, holds and compare are editor-local only: they never
rewrite patch JSON, dirty the draft, enter undo, create host parameter IDs or
emit host automation gestures.

Manual holds receive fresh canonical touch tokens. The adapter maps those
tokens to bounded VST3 user-range note identities on an internal high channel,
with independent exact identities for overlapping same-key holds. Note-off
routing pairs that exact identity rather than pitch; unknown or duplicate
cleanup remains a no-op. The shared lane matcher treats `-10000..=-1000` as
exact identity space while preserving the historical same-key fallback for
`-1` and other negative host sentinel values. Same-frame press/release remains
an ordered complete tap.

Playback publication is a bounded single-producer/single-consumer command
queue. UI publication is serialized outside the audio callback; audio consumes
fixed-size commands without allocation, locks, I/O or wall-clock timing.
Internal audition events are inserted before host event collection so
exact-token releases are not sacrificed to host-list capacity. If combined
traffic exceeds bounded adapter capacity, the conservative end-of-block panic
path prevents stuck voices while host-only in-range event semantics remain
unchanged.

The Output page also paints cumulative dropped-event diagnostics polled
outside the audio callback: unread host-input overflow, bounded adapter-queue
overflow, live-conversion overflow and their total. The audio lane records
only atomic increments; editor polling uses a lock-free revision and never
takes the render lock. These counters are diagnostic instance telemetry rather
than patch, undo, preset or host automation state, survive render-generation
replacement, and do not change the fixed event, control, live or automation
queue capacities.

Compare is one bounded atomic sequence at the canonical selected key: soft
velocity 48, exact note-off, a short silence gap, hard velocity 104 and exact
note-off. The adapter owns that sample-rate-scaled bounded timing inside
render frames rather than exposing compare as automation. A compare request
received while another compare is active is rejected whole rather than
partially interleaved. An accepted compare continues across patch or
generation replacement so the pair cannot become partial; a host processing
reset cancels the remainder with an exact note-off because the reset itself
must not be followed by newly triggered audition audio.

Rapid queue-only factory-program recall is coalesced by sequence: stale
prepared programs never publish after the newest completed request. A manual
audition lane rendered before the replacement belongs to the outgoing
generation and is not voice-tail adopted into the final program. The held
canonical token remains editor-owned, so its eventual exact release is still
consumed once in the final generation, is idempotent on duplicate cleanup, and
cannot retire an independent host note merely because both use the same
pitch.

Primary-pointer Hold activation is momentary and primary-button-only.
Keyboard/assistive Enter/Space activation may latch, but repeated key-down
without key-up does not toggle repeatedly. Pointer activation of Hold while a
keyboard latch is open releases that latch rather than layering. Pointer
capture/touch cancellation releases the active hold and suppresses immediate
reopening until the stale primary sequence completes. Page navigation away,
focus loss, capture loss, editor removal and final view drop publish
deterministic exact-token note-offs before editor-local tokens are dropped;
release ordering does not depend on the widget remaining visible. After focus
returns, a repeated press may reuse the freed plug-in user-range note identity;
the focus-loss off and repeated on remain ordered even in one frame, without
stealing a simultaneous second view's distinct host identity. Colliding
canonical touch tokens across independent views therefore remain safe, and a
repeated release in the second view is still an idempotent no-op.
Narrow audition controls wrap without shrinking hit targets, and short host
viewports clip input while wheel/keyboard focus reveals the logical content.

## Independent envelope target sections

The adapter-owned Play page consumes `envelope_target_selection_view` and
`envelope_adsr_view` for independent ENV1/ENV2/ENV3 editing. Target selection
is editor-local navigation only: it must not mutate patch JSON, undo history,
host parameters or automation, and it is not recalled as patch state. Lane
indices on screen remain stable while their canonical keys retarget to the
selected `env1`, `env2` or `env3` namespace.

Each selected envelope exposes the shared canonical focus order Attack, Decay,
Sustain, Release, Attack bend, Decay bend, Release bend, Retrigger and Reset.
The continuous lanes retain ordinary scalar exact-entry/cancel semantics.
Assigned direct and via matrix routes are read-only canonical visualization
rows derived from existing matrix topology; opening, focusing or clicking them
must not mutate route state.

The ADSR preview includes a host-owned time ruler in a bottom strip inside
the shared preview rectangle. Cumulative ruler positions must be derived from
the shared normalized handle geometry multiplied by the shared preview total
seconds; hosts must not recompute a parallel attack/decay/release geometry or
move the shared drag landmarks to make room for labels. The strip scales with
host resize, keeps labels inside the preview while prioritizing interior
landmarks on collision, and preserves the existing scalar/drag hit bounds.
Painting or resizing the ruler is read-only and emits no patch write, undo
transaction, host parameter gesture or automation event.

Reset is scoped to exactly the selected envelope's eight controls as one
semantic edit through `reset_envelope`. A changed reset publishes one complete
local structural replacement, preserves matrix routes/depth overrides and the
other envelopes, restores implicit/explicit opening representation exactly,
and emits only the dirty/refresh restart. A disabled reset is visible but
inert and nonmutating. Envelope target selection/reset adds no host parameter
IDs or host automation gestures.

Waveform/scalar preview must be derived from canonical patch JSON, canonical
descriptors and the current host-parameter overlay. Interface owns the visual
rendering. Neither side may copy DSP, generate a parallel wavetable renderer or
read audio-thread mutable state directly.

## Cohesive filter-response sections

The adapter-owned Filters page consumes the shared filter-response, frequency
inspection/ruler and two-filter interval machines rather than rederiving
frequency polarity, units, bypass state or invalid-value policy. The pair
readout is a single read-only presentation of filter 2 relative to filter 1:
signed octaves/semitones and ratio come only from `FilterPairIntervalView`,
swapped cutoffs keep their sign, bypassed filters remain explicit inactive
mathematical comparisons, and nonfinite/nonpositive cutoffs are unavailable
rather than approximated. It is mounted once in the first visible filter
status row in two-column geometry and remains mounted when narrow geometry
shows only one selected filter. The concise text is painted and the supplied
accessibility text is retained in host inspection state; native platform
accessibility objects remain unclaimed.

The pair readout has no hit target, write path, undo transaction, host
parameter ID or automation gesture. It must repaint when host-backed cutoff
automation changes the mirrored canonical state. Existing cutoff editing
remains only through the established `filter1.cutoff`/`filter2.cutoff` host
IDs and the shared frequency-ruler transaction contract.

Frequency inspection is likewise read-only shared presentation. The concise
status text displays octave band, nearest pitch and signed cents beside the
cutoff value, including sparse implicit 1 kHz defaults before any explicit
patch override exists. Machine-readable `nearest_tie`/`tie_policy` state comes
only from the shared view: exact half-cent positions resolve upward while
signed cents remain relative to the resolved note. Inspection repaints after
real host cutoff parameter writes, never quantizes or rewrites cutoff state,
and emits no host automation gesture of its own.

When narrow geometry shows one filter at a time, the F1/F2 selector state is
adapter-local navigation rather than document state. Keyboard traversal must
be able to move from either visible cutoff presentation to the other:
Shift+Tab at the visible cutoff reveals the counterpart filter with its
cutoff focused, and forward Tab wrapping after the final visible control does
the same. The traversal emits no host automation or patch mutation, and the
read-only pair interval must remain mounted in the revealed status row.

The same peer-page rule applies to the single-column O1/O2 oscillator
presentation. Crossing either end of the visible oscillator focus cycle
reveals the counterpart oscillator and lands on its first shared focus lane
(the wavetable choice), without writing patch or host automation state. The
Modulation page likewise treats the four single-LFO presentations as
traversable peers: crossing an LFO boundary moves to the adjacent collapsed
LFO and lands on Shape. In narrow LFO/Matrix geometry the forward cycle
continues LFO1 through LFO4 into the matrix and then back to LFO1, with the
reverse cycle inverted; matrix entry lands on the first canonical row control
(or Add route when no row exists). Selector state remains host-local
navigation rather than document state.

## Cohesive LFO sections

The adapter-owned Modulation page keeps one independent cohesive section per
LFO instance and consumes `lfo_section_view` rather than duplicating choice
validation, conditional activity, disabled reasons, canonical readouts, focus
order or preview semantics. The shared focus order is Shape, Division, Origin,
Global and Bipolar followed by Free rate, Fine, Phase, Delay, Fade, Width and
Step count (`1..=12`). Inactive lanes remain visible but dimmed and reject
pointer input without patch mutation; the adapter does not infer enablement
from shape/sync/origin itself.

Continuous LFO scalars use canonical transactions and publish one complete
local structural replacement with no host parameter IDs or automation
gestures. Cancellation restores the exact opening patch representation. For
free-running `lfoN.rate` exact entry, enabled continuous LFO rotaries expose
the adapter-owned exact-entry overlay through the same host-reserved readout
click or focused Enter path as other canonical scalars, and the adapter passes
typed text unchanged to shared parsing. Explicit `ms`/`s` input is an exact period reciprocal and
commits canonical Hz (`500 ms` = 2 Hz; `2 s` = 0.5 Hz), while bare numbers
and `Hz`/`kHz` remain frequency input. Fixed synchronization and structural
rate patterns own timing and refuse period entry without mutation. A host or
session-state replacement while the entry transaction is open invalidates
that transaction and must not be overwritten by its stale commit.

Fixed synchronized division lanes expose host-owned exact cycle fitting through
the same Control/Command lane activation or focused Enter. The adapter overlay
accepts only `<cycles> in <beats>`, where the cycle count is a positive integer
and the beat span is a positive integer or exact positive
numerator/denominator; it does not round-trip tempo-derived seconds or floats.
The shared `lfo_sync_fit_view` query is read-only construction evidence. When
an exact canonical division exists, one explicit Enter applies that supplied
division wire through the canonical local structural patch path in one
activation. When no exact division exists, the query result and overlay only
display the adjacent shorter/faster and longer/slower canonical divisions with
their exact resulting cycle counts; construction itself writes nothing. Up or
Down explicitly selects an available adjacent alternative, and a later Enter
commits that one supplied wire. Editing the text clears the stored query and
selection before re-entry. Free-running LFOs, rate-pattern-owned timing,
malformed input and zero counts/spans reject without mutation, and a
structural host/state replacement closes the stale overlay before any commit.
The division remains structural patch state: it has no host parameter ID and
creates no host automation begin/perform/end gesture.

The same overlay also accepts the explicit paired syntax
`l1 4 + l2 8 in 1` (the `+` token may be omitted). Explicit `l1` through
`l4` names are required so activation cannot depend on ambiguous focus
identity. Pair activation is two-stage: the first Enter captures the shared
`LfoSyncFitPairPreview` without writing and paints the exact target divisions
plus shortest common repeat when both sides fit; the second Enter is the only
commit activation. The shared commit-control view supplies enabled/error
state before activation; the shared machine validates the complete paired
target and writes both canonical division wires in one local structural
revision, or neither when either side has no exact fit. No-match adjacent
alternatives are read-only explanation and are never partially applied.
The same first capture also derives the read-only shared paired-span view.
When the requested span is not an exact common span, the overlay exposes the
nearest smaller and nearest larger exact common spans with their canonical
division assignments while keeping both requested cycle counts unchanged.
Neither alternative is applied automatically: Up or Down explicitly selects
an available span, and a later Enter recaptures the same two cycle counts at
that exact span through the shared paired-fit machine before the normal
atomic commit. Tempo never participates in the span mathematics, but the
adapter records the raw host tempo evidence at capture and refuses the
selected-span activation without mutation if that evidence has changed; this
keeps host transport context from becoming stale while preserving exact
tempo-independent arithmetic. A no-common result is explicit and read-only.
Alternative beat components outside the host entry's `u64` representation
refuse nonmutatingly rather than truncating. Canonical fine remains
unchanged, captured sync/origin/global/fine/rate-pattern state is rechecked
by the shared commit machine, and adapter structural replacement invalidates
the overlay before publication. A repeated exact target is an exact no-op.
Paired division fitting likewise has no host parameter ID and creates no host
automation gesture.

Choice lanes apply only exact wire values supplied by the shared view,
including JSON booleans for Global and Bipolar. Step count is a discrete
integer stepper: upper/lower zones step exactly one count, a center click only
focuses and a rapid center double-click resets canonically. Step value/glide
lanes remain outside this cohesive section and rate-pattern editing remains a
separate structural workflow.

The coarse/fine increment strip likewise mounts shared target wires without
host-side ordering or division reconstruction. Synchronized musical divisions
are ordered slowest to fastest by exact canonical 960-PPQ tick duration across
straight, dotted and triplet choices, so for example the default `1/4` steps
forward to interleaved `1/8D`; equal-duration ties retain canonical descriptor
order. That ordering is musical and remains available when host tempo is
missing, while valid host tempo only refreshes presentation seconds/Hz. Every
enabled activation commits exactly one previewed non-null target wire through
one canonical local structural edit and emits one dirty restart with no host
automation. Division endpoints, free partial steps and scalar endpoints expose
no target and are non-mutating. Both LFO1 and LFO2 preserve this identity
independently, and existing host automation IDs are unchanged.

While the host supplies canonical-valid tempo evidence, the adapter supplies
that real BPM plus the current playing/stopped transport state to the shared
LFO section and repaints when either atomic token changes. Fixed-division rate
captions and division-choice suffixes are presentation-only conversions, never
a second modulation clock. When no usable tempo evidence exists, the adapter
applies the shared unavailable presentation rather than using the standalone
120 BPM starting context as host evidence: division-choice tempo suffixes and
tempo-dependent Hz/seconds/tick conversions are omitted or explicitly
unavailable, free-rate seconds remain because they are tempo independent, and
transport is shown as playing/stopped only when the host supplied that state;
otherwise it is distinctly unavailable. Invalid tempo evidence invalidates the
tempo conversion without erasing a separately supplied transport state.

Fixed synchronized LFOs also mount the shared captured synchronized-to-free
conversion beside the nearest-sync inspection row. The first explicit
activation captures a fresh non-mutating preview from the current mirrored
canonical draft and exact current host-tempo evidence. That first activation
must not write. A second explicit activation calls the shared conversion
machine and writes `lfoN.sync=free` plus the paired normalized `lfoN.rate`
atomically in one draft revision only while the bitwise host tempo token,
captured division/free-rate/fine wires and captured host full-replacement
generation still match. Host state restoration is a new generation even when
the restored patch leaves every displayed conversion control unchanged, so a
stale pending confirmation is discarded without writing; the user may then
make a fresh capture and retry explicitly. Cancel discards the preview without
mutation. The adapter must not use the 120 BPM display fallback as write
evidence: missing or invalid tempo, changed bitwise tempo, stale synchronized
state, active rate ownership and free-rate range overflow reject before
mutation. The compact cancel/control geometry, focus order and painted pixels
are host-owned; conversion semantics, target conversion, validation and exact
accessibility evidence remain shared.

Preview truthfulness is shared-contract evidence: ordinary waveform and gate
previews use canonical analysis samples, while a structural rate pattern is
painted as coarse rate segments and never approximated as dense waveform
phase. Compact widths retain an LFO1-LFO4 selector; selector state is
adapter-local navigation and does not write the patch.

## Cohesive modulation matrix

The adapter-owned Modulation page consumes `matrix_section_view` rather than
duplicating route validation, canonical slot ordering, choice ordering,
geometry, status text or row-major focus order. Saved route arrays may be out
of slot order; the shared view sorts only its presentation copy, while the
patch representation remains canonical draft state. The adapter must key exact
choice edits through `Draft::set_route_field`, pass the supplied wire value
verbatim, and treat via `none`/JSON null as omission of the optional `via`
field. Plugin code must not manipulate or revalidate raw route JSON.

Matrix depth remains canonical `matrix.N.depth` through ordinary
`ScalarTransaction` input, including exact entry, cancellation of the implicit
route-depth representation and bipolar normalized conversion. Each occupied row
reserves the shared `depth_detail_bounds` lane as noninteractive explanatory
chrome. The native adapter paints the supplied `effective_line_text` and
`preset_line_text` there, so an untouched route reads as the effective signed
depth plus `same as preset`, while an override reads as distinct signed
effective and preset amounts even when those amounts happen to be numerically
equal. The lane is not a hit target, focus stop, second editor or
undo/publication path; it only explains the existing canonical depth control.
Shared spoken accessibility text uses explicit `plus`/`minus` wording instead
of relying on punctuation.

Below the canonical matrix rows, Add control and destination inspection, the
adapter mounts the shared read-only matrix slot occupancy view in the
host-owned scrolling viewport. The shared VM alone classifies all sixteen
canonical slots in stable numeric order: occupied slots distinguish enabled,
preset-depth-zero and override-disabled by exact effective-depth cause; free
slots remain explicit; and canonical preset plus effective depths are retained
without renumbering or mutation. The host may choose row pixels, clipping and
scrolling, but must not turn occupancy rows into hit targets, focus stops,
editors, undo/publication paths, host parameter gestures or automation events.
Painted occupancy text is evidence and presentation only; it is not a claim of
OS screen-reader or platform accessibility-object support.

For occupied slots, the adapter consumes `matrix_depth_pair_view` rather than
re-deriving preset/override semantics in plugin code. The shared view alone
distinguishes a preset-only effective depth from an explicit override and
preserves the critical zero-physical case: normalized wire `0.5` produces
physical override depth `0`, which wins over a nonzero preset depth. Occupancy
rows paint the shared exact pair text, including exact floating-point wire
round-trips such as `0.6000000000000001` rather than rounding them into a
cleaner but false display. Empty slots remain explicit and slot identity is
never renumbered. This paired presentation inherits the same read-only host
constraints: no hit target, focus stop, editor, patch write, undo path, host
parameter gesture or automation event.

Below slot occupancy, the adapter mounts the shared velocity-routing visibility
view in the same host-owned scrolling viewport. The shared VM alone filters
exactly the velocity-sourced matrix routes, sorts them by stable slot identity,
resolves canonical `matrix.N.depth` overrides, preserves exact signed effective
depths, discloses zero-depth routes as inaudible rather than hiding them,
excludes non-velocity sources and computes canonical destination coverage.
The host paints the shared summary and per-route text but owns pixels,
clipping and scrolling. An empty patch must paint the honest shared
no-velocity-routing state rather than fabricating coverage. These rows are
read-only evidence only: no hit target, focus stop, editor, patch write, undo
path, host parameter gesture or automation event, and no OS accessibility
object is claimed.

The matrix section also mounts the shared exact synchronized-LFO pair ratio as
a fixed read-only status row between the matrix status and scrollable rows.
Pair selection and pixels are host-owned: the adapter scans ordered distinct
pairs `(1,2)`, `(1,3)`, `(1,4)`, `(2,3)`, `(2,4)`, `(3,4)`, uses the first
available ratio and otherwise retains the first explicit not-applicable view.
The shared model alone computes reduced first-LFO-effective-period to
second-LFO-effective-period ratios, exact canonical fine through binary
rational arithmetic, decimal-string integer components, first shared cycles in
ticks/beats and accessibility evidence. Synchronized ratios are tempo
independent, so missing host tempo does not block them. Explicitly supplied
invalid host tempo is preserved as invalid evidence and rejects/omits the
ratio rather than being erased into missing tempo or replaced with a
fabricated fallback. Free-running
or rate-pattern-owned LFOs are explicitly not applicable rather than
approximated. The row has no hit target, transaction, patch write, undo step,
host parameter ID or automation gesture. It must repaint from the mirrored
canonical draft after incoming host/session replacements and local structural
edits, in both wide side-by-side and narrow selector matrix layouts, without
itself generating a parameter gesture.

The same fixed strip reserves a second read-only row for the shared exact
synchronized-LFO phase pair consumed from the input-J compatible successor.
The audio callback publishes only lock-free transport evidence: the VST3
`projectTimeMusic` quarter-note position is accepted only when it represents
an exact integer 960-PPQ tick within conservative floating-point representation
tolerance; missing, nonfinite, out-of-range or fractional tick evidence hides
the shared phase row behind an explicit exact-transport-tick unavailable row
rather than rounding or inventing a position. When exact tick evidence exists,
the adapter scans the same ordered distinct LFO pairs and passes the real
signed tick to `lfo_sync_phase_pair_view`. The shared model alone computes
Euclidean negative-pickup positions, exact effective-cycle fractions and the
inclusive distance to the next simultaneous boundary. Valid host tempo changes
do not affect those musical-grid positions, missing host tempo remains
nonblocking, and explicitly invalid supplied tempo remains rejection evidence
that omits the inspection. Seek/transport discontinuities repaint through the
normal atomically versioned visual path. The row is presentation only and has
no hit target, transaction, patch write, undo step, host parameter ID or
automation gesture; matrix keyboard and scroll navigation must not mutate
host state while it is visible.

Add/remove are topology edits through `Draft::set_route_present`: Add uses the
first free slot at zero depth, removal clears only that slot's depth override,
and a full 16-route matrix hides Add. These operations publish one complete replacement
patch with no host parameter IDs or automation gestures and emit only the
standard dirty/refresh restart.

Wide logical layouts place cohesive LFO and matrix sections side by side.
Narrow layouts use adapter-local LFO/Matrix subsection navigation that never
writes patch state. Matrix content keeps the shared full logical row geometry
inside a host-owned scrolling viewport; hit targets are not shrunk. Keyboard
focus follows source, via, destination, depth and remove for each presented
row, then Add, and matrix scrolling is host-owned chrome rather than patch or
DSP state. Topology activation must not leave keyboard focus on an invisible
row or destructive button; the adapter moves focus to a safe neighboring depth
control (or Add when no row remains) and scrolls it into view.

## Cohesive voice, routing and glide section

The adapter-owned Voice page consumes `voice_section_view` rather than
duplicating voice-mode, polyphony, filter-routing or glide validation,
activity reasons, canonical readouts, wrapping geometry or focus order. The
canonical cyclic focus order is Voice mode, Polyphony, Filter routing, Glide
time, Glide trigger and Glide type. Choice lanes apply only exact wire values
supplied by the shared view. Disabled lanes remain visible and focusable for
inspection but are inert: mono/legato mode disables Polyphony, and zero base
glide disables Glide trigger/type only when no positive static modulation
route can raise `glide.time`.

Polyphony is a canonical integer lane. Upper/lower stepper zones step exactly
one count, a center click focuses, a rapid center double-click resets, and
transactional exact entry uses the shared integer parser with the same
nonmutating-invalid/retry and cancellation semantics as other exact input.
Starting from the same explicit nondefault state, rapid center double-click
reset and exact entry of the canonical default must produce byte-identical
session state and the same single `restartComponent(kParamValuesChanged)`
host notification; neither structural path is a host parameter gesture.
Glide time reuses the existing host-backed scalar and stable host parameter
ID; the other five lanes are local structural patch edits with no new host
parameter IDs or automation gestures. Compact widths wrap the section instead
of shrinking hit targets. When the host supplies less height than the wrapped
canonical content requires, the adapter clips a host-owned viewport, scrolls
that full logical content with wheel input, and scrolls focused lanes into
view during cyclic keyboard traversal.

Structural voice edits use the same complete prepared-generation replacement
as other local structural edits. The explicit active-note policy is
replacement, not voice transfer: at the audio block boundary where the
replacement is adopted, voices already sounding in the outgoing generation
are not transferred and do not continue rendering from that generation; newly
rendered notes use the replacement patch. This preserves the current shared
generation-swap semantics and does not add voice-tail continuity. Safe scalar
edit cancellation restores the opening transaction value, and session recall
restores the complete structural patch plus existing host-backed scalar state.

## Patch macros and factory performance shortcuts

The adapter-owned Perform page keeps the two host-neutral concepts visibly and
operationally separate. `macro1` through `macro8` are patch-owned matrix
sources exposed through `macro_strip_view`; they are not preset performance
controls and do not have host parameter IDs. Each macro lane uses the shared
rotary geometry, exact-entry parser, canonical focus order and isolated
route-contribution summaries. An unmapped macro remains visible and editable,
with explicit unmapped feedback rather than a fabricated destination.

Factory `inputs.mappings` are shortcut lanes over existing canonical
destinations, consumed through `performance_mapping_view` and the shared
performance edit helpers. They are not additional host parameters. A shortcut
whose full normalized span is already host-backed reuses that target's stable
host parameter ID and balanced automation gesture; the current factory
`Vowel/Table` lane is therefore continuous host-backed `osc1.pos` input rather
than structural patch replacement. Non-host-backed or narrowed shortcut targets
use local canonical transactions and publish one complete replacement patch at
commit, emitting only the
standard dirty/refresh restart. Wobble Rate accepts only its canonical four
divisions and editing it clears rate patterns through shared draft semantics.
Unsupported mappings remain visible but disabled. Escape, pointer-capture loss,
focus loss or click-away cancellation restores the opening gesture state
exactly; no performance gesture creates or aliases a host ID.

Macro lanes precede factory shortcut lanes in keyboard traversal. Compact or
short host surfaces clip a host-owned viewport, wheel input scrolls the full
logical content without shrinking hit targets, and keyboard focus movement
scrolls the focused lane into view. Session recall restores the complete
macro-containing patch plus existing host-backed scalar state.

## Measured output peak indicator

The measured-output peak surface is read-only instrument feedback, not a patch
control. Host presentation labels it explicitly as a sample-peak measurement
and marks intersample true peak unavailable rather than approximating it. The
VST3 audio callback scans the actual stereo output buffers after rendering and
publishes bounded per-block absolute peak magnitudes through atomic max
accumulators. It performs no allocation, lock, I/O, patch write or
gain correction. A control-side service consumes those accumulators at its
existing polling cadence and owns exactly one `OutputPeakMeter` per plugin
instance; editor views only read that meter. If the host stops supplying
process callbacks, the service marks the meter unavailable after a bounded
stale cadence rather than presenting stale measurements as current evidence.

The indicator uses `peak_indicator_view` logical y-down geometry and paints
the shared clipping-hold caption (`clip idle`, `clip held` or unavailable) in
the title lane. Over-range is strictly a measured magnitude greater than `1.0`;
exact `1.0` is `AtFullScale` while the clipping latch remains idle. Resonance, cascade,
gain or other patch state are never inferred. `Reset held peak` calls only
`OutputPeakMeter::reset_held`, so it clears indicator history/latch according
to the shared semantics and must never write patch/document state or emit host
automation gestures. In particular, reset during an over-range measurement
keeps that measured value as truthful post-reset held evidence; reset after
the measurement has fallen clears the older overload normally. Reset state is
per plugin instance: one instance's reset never clears another instance's
held overload. The visible editor width, not expanded scroll-content width,
is the width supplied to the shared geometry.

## Framework-free interaction model

The reusable control should depend only on a small host-provided binding surface:

```text
snapshot() -> patch revision, parameter revision, preset name,
              canonical patch values, host-parameter overlay, measured values
begin_scalar(key)
perform_scalar_normalized(key, normalized)
end_scalar(key)
cancel_scalar(key, baseline_normalized)
select_preset(name)
replace_patch(patch_json)  // structural editing phase only
```

The scalar calls are semantic gestures after `ScalarControl` has performed all
canonical conversion. The VST3 adapter translates them to
`IComponentHandler::beginEdit`, `performEdit` and `endEdit` and updates the
controller parameter atomics before the corresponding host notification. The
native adapter instead records draft/Apply/Undo semantics. A control must not
assume that every semantic patch field is host-automatable.

The Interface pin also provides scalar-scoped `ScalarSnapshot` plus
`Draft::edit_revision()` for native consumers. A future visual adapter should
poll the revision once per frame, rebind visible scalar snapshots after
mutation and drop/reopen the editor when target/revision validation fails; it
must not serialize full patch JSON per frame. Continuous control travel remains
normalized wire position: keyboard/wheel increments use
`ScalarControl::step_gesture` so continuous fine movement is exactly one tenth
while discrete controls move one item. Linear knob drags convert cumulative
pointer-down logical-point travel with `knob_position_delta` and apply it to
`ScalarTransaction::baseline_normalized()`; native pointer capture/event
delivery and embedding remain host-owned, while reusable rotary drawing and
interaction semantics remain Interface-owned. Deep-editor grouping uses
`ControlSection::ALL`, `title`, `accessibility_caption` and `controls` rather
than consumer-local key tables. Scoped preset search may use the shared
`Preset::matches_query` implementation rather than duplicating factory metadata
matching.

The first implementation may be synchronous and polling-based. Snapshots and
transactions must be revisioned so UI does not depend on audio-thread locks or
allocation. If host automation, session restore or preset replacement changes
the effective value during an editor transaction, the plugin adapter must
invalidate or end that transaction before applying further UI input; host
automation and newer patch publication win, and cancellation must not overwrite
either with a stale baseline.

## Host automation and gestures

For `osc1.pos` the VST3 adapter must preserve this sequence for a user drag:

```text
beginEdit(0x46470003)
performEdit(0x46470003, normalized)
...
endEdit(0x46470003)
```

Host automation remains sample-accurate through the existing parameter queue.
Editor gestures are control-thread operations; they never take the audio render
lock or allocate in the audio callback. The documented precedence is that the
controller value is the block initial value, while a queued host point overrides
it from that point onward. A control-thread gesture made while a block is
rendering is not retroactively sample-accurate in that block and is observed no
earlier than the next block. If the host has no component handler, the local
control value may still change, but the harness must report that host automation
notification was unavailable.

## Presets and structural edits

Preset selection and structural patch replacement use canonical patch JSON. The
plugin adapter prepares a complete replacement generation off the audio
callback: render state and its matching parameter bank are one owned unit.
Publication makes that parameter bank control-visible immediately, while the
audio callback adopts the render/bank pair together at the next block boundary.
Automation writeback uses only the bank captured with the render generation at
the start of the block, and unqueued parameters have no writeback store. An
outgoing block therefore cannot overwrite either the replacement patch values
or a control edit made after publication. Explicit queued host automation
remains authoritative for the block and generation that received it. Local
ENV preservation replacements are the one deliberate carry-forward case:
the exchange records bounded explicit-automation writeback epochs, and when
the incoming generation is adopted a lane copies the outgoing final value only
if that lane's writeback epoch advanced after the replacement was published.
This atomic handoff preserves racing host automation without exposing
structural lanes as host parameters. A writeback already complete before
publication cannot contaminate a pending preset or overwrite a control edit
made on the replacement bank. Preset and program replacements do not opt in
and keep their authored values.

A zero-frame, bufferless `process` call is a bounded control-queue flush, not
an audio render. Performance-input points are limited to the shared
128-point-per-lane automation capacity even when the host supplies a denser
same-sample queue; the last accepted in-scope point is authoritative and the
overflow suffix is never scanned as automation. Program input captured by that
flush is only a control-worker request: patch preparation and publication occur
off the audio callback, adoption still waits for the next nonzero audio block
boundary, and the replacement factory generation keeps its authored performance
values rather than carrying dense bend writeback from the outgoing generation.

Structural controls are not exposed as continuous host automation until their
transition contract is reviewed. Factory preset selection is therefore not a
begin/perform/end gesture and the program parameter is not continuous
automation. An editor-initiated selection performs the internal patch swap and
then notifies the host once with `restartComponent(kParamValuesChanged)`; it
must not emit `performEdit` for every affected parameter. Session state remains
self-contained patch JSON plus the exact stable host parameter values.

Rejected host state never partially replaces the live patch. The adapter keeps
a control/UI-thread diagnostic revision outside the audio path; an open editor
repaints its header with `Session state rejected · last valid sound preserved`
for malformed, unreadable, oversize, mismatched or otherwise rejected state.
When canonical render preparation rejects an embedded oscillator recipe that is
absent from the catalog, the diagnostic names it as `Missing recipe <name>`
followed by `last valid sound preserved`. The diagnostic is presentation-only,
emits no host parameter gesture, preserves the last valid sound, and clears
after a successful valid state restore.

## Embedding contract

The plugin owns `IPlugView` implementation and host window integration. The
shared editor supplies content size/preferences and drawing/input behavior;
the plugin adapter owns parenting, platform window handles, resize negotiation
and DPI scale. The canonical host-neutral embedding preference is
`rizz-vm::forge::embedding::EMBEDDING_PREFERENCE`: preferred logical size
`1280x720`, minimum logical size `420x280`, resizable and no fixed aspect
ratio. `effective_scale_factor` is the canonical host-advisory scale rule,
with fallback `1.0` when scale negotiation is missing or malformed. The VST3
adapter translates those logical extents to final integer physical `ViewRect`
values, owns constraint clamping/native resize and exposes
`IPlugViewContentScaleSupport`; scale changes are published to the host through
`IPlugFrame::resizeView` when a frame is present. Initial target embedding surfaces:

- Windows: `HWND`
- Linux: X11 window parent where supported by the host
- macOS: `NSView` when macOS packaging begins

Harness results must be labeled separately from embedded-host results. If a
harness is headless, it verifies semantic binding and parameter synchronization
only; it is not evidence of visual embedding, focus, scaling or window parenting.

Current plugin harness status: production `createView` returns a native
editor shell for `ViewType::kEditor`. On Windows it creates a child `HWND`
and rasterizes the shared seven-control rotary, independent ENV1/ENV2/ENV3 ADSR target sections, cohesive
filter-response sections, cohesive oscillator-source sections, cohesive LFO
sections, cohesive voice/routing/glide sections, measured-output peak page
and factory-browser surface through GDI;
text commands
are baseline-aligned to match the logical Interface text contract. On Linux it
creates a mapped X11 child window carrying
`_XEMBED_INFO` version/flags `(0, 1)` after mapping, dynamically loading
libX11 at runtime so headless or non-X11 installations can still load the
audio plugin. Interface owns logical geometry, text and interaction semantics,
while Plugin owns physical scaling, colors, native rasterization, pointer
capture, browser input routing and host notification. The harness verifies
production view creation, platform support reporting, real native child
parenting, XEmbed registration, native resize geometry, detach destruction,
re-open, UI-thread confinement, parent-first destruction robustness,
independent scalar-gesture lifetime and non-unit scale negotiation for
simultaneous overlapping views, canonical keyboard/wheel scalar stepping,
close-without-writeback for open scalar gestures, shared control
geometry/text, browser overlay z-order/input interception, clipped
scrolled browser rows, visible search/Clear/zero-match chrome,
previous/next factory-bank navigation, identity-guarded row activation,
edited-patch replacement confirmation/cancellation and nonmutating
clear-to-selection,
host-value visual invalidation, canonical selected-envelope curve painting and lane input, canonical
filter-response painting, paired cutoff/resonance lanes, mode/cascade/negative
input, off-mode direct-manipulation rejection, exact direct-drag cancellation,
atomic mixed-lane publication, canonical oscillator active-frame previews,
host-backed oscillator position/level input, structural warp/unison/tuning
input, oscillator unison-stack presentation across resize and oscillator
focus-order traversal, canonical LFO waveform/gate and
structural-rate previews, exact LFO choice wires, conditional inactive-lane
rejection/dimming, LFO focus-order traversal, integer step-count input and
independent per-LFO state. The adapter-owned Output page paints
the canonical measured stereo lanes, held-peak markers, full-scale reference,
explicit sample-peak/unavailable-true-peak status, clipping-hold caption and
indicator-only reset button. At sizes that can fit the section, the
seven host-backed rotaries move to the top row and the independent ENV1/ENV2/ENV3 ADSR target sections
section is placed beneath them; smaller sizes retain the prior centered rotary
layout without clipping a partial envelope section. The adapter-owned Filters
page places the two cohesive response sections side by side when their minimum
logical width fits and uses an F1/F2 selector in narrower single-column
geometry. Oscillator sections use the same adapter-owned page model, with an
O1/O2 selector in narrow single-column geometry and compact minimum-height
geometry that uses only unused factory-strip padding. The Modulation page uses
the same cohesive-section model with an LFO1-LFO4 selector at compact widths.
The Output page keeps the peak indicator independently reachable instead of
squeezing it into the already dense playable surface. At compact widths the
header compacts page navigation and omits factory/edit-status text only when
it still would collide. Patch-name clipping is presentation-only and is
computed in logical units at Unicode scalar boundaries: host DPI scaling keeps
the same logical clipped text while native pixels scale, compact/wide resize
recomputes the prefix, and the full patch/session name is never truncated in
state. This
is not yet the complete professional Forge editor, remaining deep sections,
complete global focus traversal or accessibility surface.

## Threading and real-time rules

- UI/control threads may prepare patch data, serialize JSON and allocate.
- The audio callback never allocates, locks, performs I/O or accesses editor
  objects.
- Parameter values cross to audio through the existing atomics/automation
  queues.
- Patch replacements cross through the prepared render+parameter-generation
  handoff; the callback moves ownership only and never clones or drops the
  shared parameter-bank allocation.
- Telemetry for visual modulation feedback must be bounded, revisioned and
  snapshot-based; no shared mutable audio object is read by the UI.
- Output peak measurement is the inverse direction: audio publishes only
  bounded atomic per-block maxima; control/UI threads own meter state, locks,
  reset input and painting.
- `Draft::modulation_travel` is the shared static travel-bound query for one
  continuous scalar destination. Its low/base/high values are conservative
  normalized positions inferred from current route source ranges before the
  destination clamp; they are not live playback, host automation output or an
  audio-thread value stream. An embedding host may paint them as a travel arc
  and must rebuild them when the draft edit revision changes.
- The VST3 rotary renderer paints that shared travel as a thin outer ring: the
  low-to-base span and base-to-high span are separately colored, the base has
  its own radial landmark, and endpoints that reach normalized zero or one use
  a distinct clipped-extent landmark. Angular positions come only from the
  shared normalized low/base/high triple mapped onto the existing rotary sweep;
  the adapter does not infer route polarity, multiply via ranges or duplicate
  matrix arithmetic. Inverted or bipolar via routes therefore keep the shared
  conservative bounds exactly, while painting and host resize remain read-only
  and must not move the rotary hit region or emit a host gesture.

## Headless adapter implementation status

`plugins/forge-vst3/src/scalar.rs` is the consumer-owned production headless
binding. It mirrors the seven host-backed scalar positions into a validated
canonical draft, opens a real `ScalarTransaction`, applies canonical
`Gesture::SetPosition`, `SetPlain`, `Step`, `Reset` and `Type` inputs through
`ScalarControl`, and maps only resulting canonical normalized positions onto
stable VST3 host IDs.
Cancellation is a shared transaction cancel followed by one explicit restored
`performEdit` when the transaction restored a changed representation. Host
revision supersession remains adapter-owned because host automation does not
mutate the editor-local draft. Host writes publish through value-first atomics:
an odd/even write sequence brackets the authoritative host-value mirror and
parameter-bank write, and the visible revision increments only after the value.
`begin` uses bounded sequence/revision validation plus an active-writer count so
an even sequence during two overlapping host writes cannot be mistaken for an
idle bank. Change/cancel paths write locally, revalidate before host
notification and suppress stale `performEdit` when supersession is already
visible. Repair is a bounded seqlock-style mirror write whose sequence and
revision must both remain unchanged, with no active writer, before it is
attempted and again before it is accepted. The bank write is a guarded
compare-exchange against the bank value captured with the mirror rather than an
unconditional store; a concurrent host bank write therefore makes that repair
iteration fail instead of letting an older mirror overwrite the newer host
value. If bounded retries exhaust while host writes continue, the latest host
write remains in the bank rather than forcing a final stale repair.
A host write that starts after the final validation remains outside any
lock-free happens-before edge: if it completes in the validation/notification
gap, the emitted `performEdit` cannot be unsent, so the adapter performs a
post-notification reconciliation and reports the edit as superseded. That is a
documented concurrent-ordering boundary, not silent loss of the host value. The
audio callback participates only through atomic loads/stores and counters; it
takes no lock and allocates nothing. Component teardown closes any open host
gesture without cancellation writeback before dropping the component handler.
A dedicated host-undo trace regression drives changed-drag cancellation,
unchanged cancellation, invalid and valid exact-entry cancellation, editor
close, and host-superseded cancellation. It validates the begin/perform/end
grammar rather than only counting callbacks: no nested `beginEdit`, no
`performEdit` outside an open transaction, no missing `endEdit`, fresh
cancellation restores the opening baseline inside the same complete edit, and
close or host supersession emits no stale restoration.

`rizz_vm::forge::vectors` is the shared host-neutral conformance catalog. The
plugin harness validates the pinned eighteen scalar, nine direct and six
structural/topology interaction vectors, the factory-browser vectors, the
factory session workflow, the stale-Apply fixture, the auxiliary-envelope vector report
the oscillator-section vector report, the measured-output peak vector report,
the LFO-section vector report, the voice-section vector report, the
macro-strip vector report, the factory performance-mapping vector report and
the canonical accessibility-vector report, including five editable-value vectors and the seven-control
rotary-surface report, against a plugin conformance target.
Production behavior still uses the underlying
`ScalarControl`, transaction, embedding and direct-drag primitives rather than
embedding vector replay or the example binary; structural vectors are shared
draft expectations and do not imply that the native shell already exposes
route, rate-pattern, preset-browser or macro controls. The catalog is
framework-free test evidence, not a widget, render boundary, desktop dependency or transfer
of Interface-owned visual/focus ownership.

The production native shell consumes this adapter in tests and through
`createView`. Wheel input and arrow-key input use canonical `Gesture::Step`
rather than plugin-local step conversion; Shift selects the canonical fine
step, Ctrl/Command arrows remain host-reserved, and arrow key-up is consumed
only when it matches the key code and modifier chord of a consumed key-down.
Unmodified Delete or Home resets the focused scalar through the canonical
descriptor default in one balanced host gesture; Control/Alt/Command+Delete
or any modified Home remains host-reserved and does not edit. Consumed
ownership is tracked independently per arrow and for reset keys so overlapping presses
do not steal each other's releases, and focus loss clears stale ownership;
key-up remains a no-op complement rather than another edit. Host-mediated VST3
keyboard handling through `IPlugView` remains available so unhandled host
shortcuts remain host-owned. On Linux the native X11 child additionally
selects exposure, button, pointer-motion and key-press input and polls it
through the host-provided `Linux::IRunLoop` on the UI thread. On Windows the
child subclass receives printable `WM_CHAR` input and the browser-relevant
`WM_KEYDOWN`/`WM_SYSKEYDOWN` keys directly. Windows native key classification
reads actual OS keyboard state at message time rather than maintaining shadow
modifier state; host-mediated `IPlugView` input uses the explicit modifier
bits supplied by the host. Native key presses are used only
for the factory-browser search while that search field is explicitly focused
or for transactional exact entry while an edit is active; the child requests
keyboard focus for those fields and returns focus to its native parent when
the field, browser or exact edit closes. The browser status row exposes
adapter-owned previous/next factory-bank controls, and Shift+Up/Shift+Down
perform the same navigation while browser search is focused. Bank navigation
cycles the canonical factory bank order, writes only the shared exact scoped
query produced by `scoped_factory_metadata_query("bank", ...)`, and leaves all
matching/filtering in the shared `Preset::matches_query` implementation. The
first navigation in one bank-navigation episode retains the pre-navigation
query in editor-local state; Escape cancels that episode by restoring the
query and returning the cursor to the current selected identity without touching
the loaded patch, program or host gesture
state. Typing, Backspace, Delete, Clear or successful selection ends that
episode according to the existing browser ownership rules. Closing the chooser
without row activation remains navigation cancellation and must not change the
program.

While the factory chooser is open it is modal adapter chrome: browser rows,
search and confirmation controls receive pointer input before the underlying
page/header hit targets, while the browser button remains the explicit close
control. Factory-row activation uses the shared `ReplacementConfirmation`
assessment rather than an adapter-owned dirty heuristic. The adapter has no
draft-mutating browser audition, so activation-time `request` is the canonical
snapshot boundary. Activation of the same live working sound is a nonmutating
no-op, including a clean same-name factory row.
A clean factory origin selects immediately. A dirty factory/custom draft, an
edited library-backed custom origin, or a non-default custom patch whose origin
is missing requires confirmation; this explicitly includes importing or
activating the same preset name when the live host state has been edited. The
first destructive activation is nonmutating and stores the shared pending
confirmation plus adapter-owned row identity for that exact row. The compact
status row presents the shared assessment title and canonical Keep/Replace
labels in cancellation-first order. Explicit cancellation restores and reveals
the activating row cursor in the adapter keyboard model. The Replace
control, Enter, or a second activation of the same row consumes the shared
pending candidate exactly once through the canonical browser selection path;
Keep or Escape cancels. Cancellation retains the query and browser-search
keyboard focus, makes no program/parameter/host-gesture change, and does not
touch audio. Typing, Backspace, Delete, Clear, cursor movement, bank
navigation, clicking outside the chooser, closing the chooser, view focus loss,
or editor detachment also cancel the pending confirmation. Host automation,
session restore and host-initiated preset recall are never intercepted by this
editor-local guard; the mutation-sensitive subject revision invalidates the
pending row on the next control-frame presentation without rolling back or
overwriting the host-owned replacement.

Pressing a host-reserved
Control, Alt/Meta or Command/Super modifier—or receiving an already modified
host-reserved chord—ends browser-search focus or cancels exact entry without
editing; Windows waits
for the actual chord so AltGr remains a typing modifier, then forwards that
host-reserved chord toward its parent. Unmodified Tab and Shift+Tab traverse
the seven host-backed playable rotaries in the canonical cyclic order before
adapter-owned section focus lanes; Escape with no active edit remains unhandled so the host focus chain
can leave the surface. Rotary keyboard traversal and other plugin keys
remain host-mediated. Pointer capture
is limited to an active left-button drag and is released on commit, cancel,
focus loss, explicit capture loss or teardown. Pointer deltas are converted
from physical pixels back to logical points before calling Interface reducers.
Resizing the native parent does not implicitly cancel an active captured drag.
Detachment drops the native child, drag state and queued native input, releases
capture, unregisters run-loop callbacks and closes an open host gesture without
writing either baseline or current value back. The `IPlugFrame` reference itself
remains valid until the host explicitly clears it with `setFrame(null)`, so
reattachment to a new parent must re-register native input and timer callbacks
without requiring another `setFrame` call.

## Harness plan

Initial plugin-side harness coverage should be executable without a custom UI:

```sh
cd plugins/forge-vst3
cargo test --locked editor_ -- --nocapture
```

Required cases:

1. descriptor round trip for `osc1.pos` at 0.62;
2. semantic begin/perform/end produces the exact host ID gesture sequence;
3. controller parameter value and rendered automation reflect the edit;
4. host automation still wins sample-accurately when both gesture and queued
   automation exist according to the documented precedence;
5. preset replacement uses prepared handoff and preserves session restore;
6. missing component handler is reported distinctly rather than mistaken for
   recorded host automation;
7. cancellation restores the pre-gesture baseline only while the transaction is
   fresh; direct host writes, queued host automation, session restore and patch
   replacement supersede stale transactions;
8. closing/detaching the view ends an open host gesture without writing either
   baseline or current value back over host automation;
9. production view creation, real native parent attach/resize geometry/detach
   destruction/reopen and UI-thread confinement are exercised;
10. plain/text/reset input uses canonical descriptor conversion (including log
    cutoff conversion) without plugin-local taper math;
11. component teardown closes an open scalar host gesture without cancellation
    writeback before the component handler is dropped;
12. a queued host update injected between the scalar-bank snapshot and revision
    capture causes begin to retry/reacquire the host baseline;
13. a queued host update injected after the cancel freshness check is not
    overwritten by the stale baseline, keeps its authoritative value, and leaves
    begin/perform/end notifications balanced;
14. a completed host automation injected between local cancel write and
    freshness validation suppresses the stale `performEdit`, and a second host
    automation injected after mirror capture but before mirror repair causes the
    repair to retry and publish the newer mirror in the bank and next snapshot;
15. host automation injected after final validation but before `performEdit`
    proves the irreducible notification-ordering boundary: the emitted edit
    cannot be unsent, the operation is reported superseded and post-notification
    repair preserves the host bank value;
16. two overlapping host writers keep the transaction closed even when the
    odd/even write sequence is transiently even, because the active-writer count
    is nonzero;
17. a host bank write injected after mirror/revision validation but before
    repair makes the guarded compare-exchange fail, so the next retry starts
    with the newer host bank intact;
18. distinct host values injected at every mirror-repair probe (`.4/.5/.6/.7`)
    exhaust the bounded retry without storing the fourth old mirror over the
    newest value; final bank, next transaction snapshot and rendered audio use
    `.7`;
19. content-scale negotiation uses the shared logical embedding preference,
    falls back to scale `1.0` for missing/malformed host scale, preserves
    logical size across scale changes, notifies `IPlugFrame::resizeView` with
    the actual view pointer and scales native child geometry when no frame is
    available;
20. arrow-key input consumes canonical coarse and Shift-fine steps through
    balanced host begin/perform/end gestures, while Ctrl/Command arrows,
    unrelated keys and all key-up events remain host-available unless they are
    no-op key/code-plus-chord complements to consumed key-downs; unmodified
    Delete performs one balanced canonical reset while reserved Delete chords
    remain host-owned; overlapping arrows keep independent release ownership
    and focus loss clears stale consumed-key state;
21. rotary drag continuity re-anchors Shift transitions and post-reserved
    modifier noise without retroactive rescaling, capture loss cancels a
    fresh drag or closes a host-superseded drag exactly once without stale
    writeback, expanded-to-compact row reflow preserves the captured
    destination through balanced commit, and compact-to-expanded view loss
    closes exactly one gesture without stale reattached input;
22. filter-response sections bind paired cutoff/resonance lanes and structural
    choices, reject direct manipulation while off, cancel exactly, publish a
    changed `FilterDrag` as one local structural edit without cutoff automation,
    and keep independent cutoff rotary input host-backed;
23. measured output peaks come from actual stereo output blocks, remain
    per-instance, accumulate across fast offline blocks until the control-side
    cadence consumes them, expose the explicit unavailable state when process
    input stops, and route reset only to indicator state with no patch or host
    automation write;
24. cohesive LFO sections use exact supplied choice wires (including boolean
    wire values), skip/reject inactive conditional lanes without mutation,
    keep independent per-LFO state, publish continuous and integer lanes only
    as local structural replacements, restore cancellation exactly, retain the
    compact LFO selector and paint structural rate patterns without dense
    waveform approximation;
25. cohesive voice sections use exact supplied choice wires, visible-but-inert
    disabled lanes, positive-modulated zero-base glide enablement, canonical
    integer and glide exact entry/cancellation, six-item cyclic focus,
    compact wrapping, clipped host-owned scrolling/focus reveal, no new host
    IDs and complete session recall.


### Draft compare inspection

The plugin mounts the shared `DraftCompare` session contract as editor-local
inspection state. Its loaded-patch baseline is the mirrored patch captured when
the host editor session was clean; local scalar, performance and structural
edits make the canonical compare entry available. Entering compare never emits
`beginEdit`/`performEdit`/`endEdit`, restart, undo, preset or patch publication.
The panel borrows the immutable loaded patch only for canonical difference
formatting: scalar rows, route and rate-pattern topology counts, and preset
identity. `Back to draft` exits inspection only; it never cancels edits,
applies the draft or changes the host parameter bank. A newer mirrored edit or
same-instrument revision rebind automatically exits compare. Pointer and
keyboard activation move focus to restore on entry and back to the compare
entry on restore. The detail rows are clipped inside their own scrollable
panel so long comparisons remain reachable in short hosts.

When edited controls differ, the panel mounts shared `patch_diff_view` rows in
stable `ControlSection::ALL` section groups. The adapter owns only the filter
box, pixels, scrolling and row hit targets: filtering passes raw host text to
the shared trimmed case-insensitive key/section/caption query, concise row text
and patch-level accessibility text are canonical shared strings, and zero
matches remain an edited state rather than a clean patch. Matrix routes and
rate patterns stay topology evidence outside control rows. Activating a visible
control row is navigation only: inspection closes, the owning page/section is
revealed, and the canonical control receives focus without `beginEdit`,
`performEdit`, `endEdit`, restart, patch mutation, undo or any host parameter
write. Host screen-reader objects remain outside this adapter; the canonical
accessibility text is painted evidence, not a platform accessibility claim.

The VST3 adapter has no document Apply model. It therefore constructs the
compare mirror from the session-local baseline plus current canonical mirror
and uses `DraftCompare` only for inspection state and difference semantics.
This adapter bridge does not create host parameter IDs, voice tokens, undo
actions or a second DSP/patch implementation.

Visual embedding acceptance remains separate: pointer/keyboard access, reverse
and forward traversal, Enter activation, resize, clipping, focus and DPI in a
named host on each supported OS.

## Current gaps

- Production `IPlugView` exposure now provides the native shell, seven
  host-backed rotary controls, the independent ENV1/ENV2/ENV3 ADSR target sections, cohesive
  filter-response sections, cohesive oscillator sections, cohesive LFO
  sections, cohesive voice/routing/glide sections, measured-output peak page
  and the factory browser described above,
  including VST3 content-scale negotiation against the shared logical
  embedding contract. REAPER Linux scripted XTEST pointer input, host-value
  visual invalidation, playback editor reopen and save/reopen render evidence
  are covered by the interactive A1.1 harness; Carla Linux covers wheel/drag
  state in the `.carxs` harness. Wayland, macOS `NSView`, complete global
  keyboard traversal, clipping, remaining deep editor sections, true
  per-monitor DPI validation and commercial-host visual validation remain
  open.
- The production headless adapter consumes `rizz-vm` `ScalarTransaction`
  directly from the pinned Interface VM tree. Its normal dependency chain
  introduces no GUI framework, Rune, egui or desktop application dependency.
  Windows uses OS windowing APIs through `windows-sys`; X11 is loaded
  dynamically at runtime only when a host attaches an X11 editor view.
- Host component-handler gesture storage/forwarding is implemented for
  host-backed scalars and covered by the native shell/scalar harness. The
  seven-control playable surface is wired through it; independent ENV1/ENV2/ENV3 ADSR sections, filter
  response, oscillator-source, cohesive LFO and cohesive voice sections are
  wired through the same binding; measured output uses the shared read-only peak contract rather
  than scalar transactions. Deeper shared visual sections beyond those lane
  sets are not.
- Structural patch editing UX beyond the envelope/filter/oscillator/LFO/voice
  lane sets, visual modulation telemetry, OS accessibility exposure and DPI-aware visual
  content belong to the shared editor milestone. Envelope direct graph-handle
  manipulation is not yet routed by the plugin even though the scalar lanes and
  canonical preview are bound.
