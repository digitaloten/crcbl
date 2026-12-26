# A `_` arm for one new capability passes the lint

2026-12-27

Every backend's `supports` match carries
`#[deny(clippy::wildcard_enum_match_arm)]`, so that a capability added to the
enum must be answered in each. The lint does not fire when `_` stands for
exactly one variant, which is the case right after one capability is added.
Leaving the arm out is still a compile error.

Checked with clippy 1.98.1 on a three-variant enum: with `_` covering the last
variant that lint alone passes, and adding
`clippy::match_wildcard_for_single_variants` makes it an error.

What it takes: add the second lint beside the first at each place that has it
(`crcbl-vk`, `crcbl-dx12`, `crcbl-mtl`, `crcbl-webgpu`, the null backend and
`crates/crcbl/tests/hal_seam_e2e.rs`), and show each one failing on a temporary
`_` for a single variant.
