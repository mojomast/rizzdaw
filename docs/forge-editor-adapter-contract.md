# Forge editor adapter contract

Status: active plugin-owned headless adapter contract. The plugin consumes
Interface commit `581046ea19c8916bea6ac6b9ba55bbbeca6a3848` through the exact
`crates/rizz-vm` tree `661cc5285c5ef79aa19ca7a83aebbe5ff11e5f9d`. That tree is
additive over the IF-LFO tree and includes the cohesive modulation-matrix
contract with canonical slot-order presentation. This document defines the plugin-owned boundary only; it does not
assign the shared visual implementation to the plugin agent.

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

## Transactional exact entry

The seven host-backed playable rotaries expose exact typed input as an
adapter-owned editing overlay in the canonical readout rectangle. Unmodified
Enter while a playable rotary is keyboard-focused opens the transaction; a
Control/Command click is an exact-entry activation only inside that canonical
readout and otherwise remains host-reserved. Opening exact input begins one
ordinary balanced host transaction before any mutation.

Only explicit Enter commits. The typed text is passed through canonical
`parse`/`Gesture::Type` handling in the already-open `ScalarTransaction`.
Malformed input is nonmutating, leaves that same transaction open for retry,
and displays transient adapter-local parse feedback; editing the text clears
that feedback. A valid correction commits and closes, including a correction
that resolves to the unchanged underlying value. Confirming the unedited
opening text is a cancellation so rounded display text never quantizes the
stored value. Transient parse feedback is clipped inside the readout rectangle
rather than drawn over the caption or section text beneath it.

Escape cancels an active edit. Focus loss, clicking outside the edit or Tab
focus movement before confirmation also cancel without committing; Tab then
continues the canonical cyclic rotary traversal. While editing, character
input insertion plus Backspace/Delete and Left/Right/Home/End cursor movement
are scoped to the edit. Delete or Home reset the rotary only when no exact
edit is active. Escape with no active edit remains unhandled so the host outer
focus chain can leave the surface. Host-reserved Control/Alt/Command chords
cancel any unconfirmed edit and remain host-owned.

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
the current embedding phase. ENV1 ADSR, the cohesive filter-response sections,
cohesive oscillator-source sections, cohesive LFO sections and cohesive
modulation-matrix sections are deliberate local structural exceptions. The seven continuous ENV1 ADSR/bend lanes, the
DSP-backed retrigger choice, filter resonance, filter mode, cascade,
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

Independent filter cutoff rotary input remains host-backed automation with the
canonical begin/perform/end sequence. Direct frequency-response graph input is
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

Waveform/scalar preview must be derived from canonical patch JSON, canonical
descriptors and the current host-parameter overlay. Interface owns the visual
rendering. Neither side may copy DSP, generate a parallel wavetable renderer or
read audio-thread mutable state directly.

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
gestures. Cancellation restores the exact opening patch representation.
Choice lanes apply only exact wire values supplied by the shared view,
including JSON booleans for Global and Bipolar. Step count is a discrete
integer stepper: upper/lower zones step exactly one count, a center click only
focuses and a rapid center double-click resets canonically. Step value/glide
lanes remain outside this cohesive section and rate-pattern editing remains a
separate structural workflow.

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
route-depth representation and bipolar normalized conversion. Add/remove are
topology edits through `Draft::set_route_present`: Add uses the first free
slot at zero depth, removal clears only that slot's depth override, and a full
16-route matrix hides Add. These operations publish one complete replacement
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

## Measured output peak indicator

The measured-output peak surface is read-only instrument feedback, not a patch
control. The VST3 audio callback scans the actual stereo output buffers after
rendering and publishes bounded per-block absolute peak magnitudes through
atomic max accumulators. It performs no allocation, lock, I/O, patch write or
gain correction. A control-side service consumes those accumulators at its
existing polling cadence and owns exactly one `OutputPeakMeter` per plugin
instance; editor views only read that meter. If the host stops supplying
process callbacks, the service marks the meter unavailable after a bounded
stale cadence rather than presenting stale measurements as current evidence.

The indicator uses `peak_indicator_view` logical y-down geometry. Over-range
is strictly a measured magnitude greater than `1.0`; resonance, cascade,
gain or other patch state are never inferred. `Reset held peak` calls only
`OutputPeakMeter::reset_held`, so it clears indicator history/latch according
to the shared semantics and must never write patch/document state or emit host
automation gestures. In particular, reset during an over-range measurement
keeps that measured value as truthful post-reset held evidence; reset after
the measurement has fallen clears the older overload normally.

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

Structural controls are not exposed as continuous host automation until their
transition contract is reviewed. Factory preset selection is therefore not a
begin/perform/end gesture and the program parameter is not continuous
automation. An editor-initiated selection performs the internal patch swap and
then notifies the host once with `restartComponent(kParamValuesChanged)`; it
must not emit `performEdit` for every affected parameter. Session state remains
self-contained patch JSON plus the exact stable host parameter values.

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
and rasterizes the shared seven-control rotary, ENV1 ADSR, cohesive
filter-response sections, cohesive oscillator-source sections, cohesive LFO
sections, measured-output peak page and factory-browser surface through GDI;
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
identity-guarded row activation and nonmutating clear-to-selection,
host-value visual invalidation, canonical ENV1 curve painting and ENV1 lane input, canonical
filter-response painting, paired cutoff/resonance lanes, mode/cascade/negative
input, off-mode direct-manipulation rejection, exact direct-drag cancellation,
atomic mixed-lane publication, canonical oscillator active-frame previews,
host-backed oscillator position/level input, structural warp/unison/tuning
input and oscillator focus-order traversal, canonical LFO waveform/gate and
structural-rate previews, exact LFO choice wires, conditional inactive-lane
rejection/dimming, LFO focus-order traversal, integer step-count input and
independent per-LFO state. The adapter-owned Output page paints
the canonical measured stereo lanes, held-peak markers, full-scale reference,
explicit unavailable state and indicator-only reset button. At sizes that can fit the section, the
seven host-backed rotaries move to the top row and the canonical ENV1 ADSR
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
it still would collide. This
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

`rizz_vm::forge::vectors` is the shared host-neutral conformance catalog. The
plugin harness validates the pinned eighteen scalar, nine direct and six
structural/topology interaction vectors, the factory-browser vectors, the
factory session workflow, the stale-Apply fixture, the ENV1 ADSR vector report
the oscillator-section vector report, the measured-output peak vector report,
the LFO-section vector report and the canonical accessibility-vector
report, including five editable-value vectors and the seven-control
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
the field, browser or exact edit closes. Pressing a host-reserved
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
    modifier noise without retroactive rescaling, and capture loss cancels a
    fresh drag or closes a host-superseded drag exactly once without stale
    writeback;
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
    waveform approximation.

Visual embedding acceptance remains separate: pointer/keyboard access, reverse
and forward traversal, Enter activation, resize, clipping, focus and DPI in a
named host on each supported OS.

## Current gaps

- Production `IPlugView` exposure now provides the native shell, seven
  host-backed rotary controls, the canonical ENV1 ADSR section, cohesive
  filter-response sections, cohesive oscillator sections, cohesive LFO
  sections, measured-output peak page and the factory browser described above,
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
  seven-control playable surface is wired through it; ENV1 ADSR, filter
  response, oscillator-source and cohesive LFO sections are wired through the
  same binding; measured output uses the shared read-only peak contract rather
  than scalar transactions. Deeper shared visual sections beyond those lane
  sets are not.
- Structural patch editing UX beyond the ENV1/filter/oscillator/LFO lane sets,
  visual modulation telemetry, OS accessibility exposure and DPI-aware visual
  content belong to the shared editor milestone. ENV1 direct graph-handle
  manipulation is not yet routed by the plugin even though the scalar lanes and
  canonical preview are bound.
