# U10 · Wavefolder transfer visualization — read-only investigation

Secondary note only; no U10 files were edited.

## Findings

* `experimental/rune/src/studio/workspace_ui/transfer.rs` provides the
  shared wavefolder transfer display (UIW25) with two explicitly distinct
  datasets: `analytical` (static analytical curve) and `measured` (real
  fixed-experiment capture), separate labels, an empty-state message when the
  active dataset is missing, and a disabled mode switch for an unavailable
  dataset. It requires a `TransferHost`.
* No Studio implementation of `TransferHost` exists and the view is not
  mounted anywhere in Studio today.
* The Shaper pedal (`studio/fx.rs::shaper_layout`) is a data-driven drive box
  with curve selection, drive, bias, output, mix and oversampling controls,
  plus a decorative engraved motif (`pedal_motif`). It has no measured
  transfer capture provider. The stock `Shaper` DSP transfer formulas in
  `crates/rizz-dsp` could in principle supply an analytical curve when the
  selected curve/drive/bias/output values are read, but that would be a
  static calculation only.
* A measured mode has no real experiment source yet. Mounting the component
  must therefore not substitute the analytical curve for measured data (or
  vice versa); the `measured` dataset should remain empty until a real
  off-line/measured capture path exists and is owned by RE2/DSP.
* If U10 is picked up later, the narrow integration would be a Studio
  `TransferHost` adapter (model built from real Shaper params + a clearly
  labelled analytical curve; measured left empty), an explicit label of the
  analytical formula source, and tests proving the two modes never alias.
