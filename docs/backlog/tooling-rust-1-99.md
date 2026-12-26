# Move to Rust 1.99, whose `rust-lld` no longer corrupts its heap

2026-12-26

The pinned 1.98.1 ships lld 22.1.8, which can crash while linking when the
number of CPUs it may use grows ([known issues](../known-issues.md)). 1.99.0
ships lld 23.1.1, which does not. Keep this item until the pin has moved.

The bump is its own change, as `rust-toolchain.toml` says: the channel there,
`rust-version` in the workspace `Cargo.toml` (`ci.yml`'s `package` job compares
the two), and whatever new clippy lints find. Then delete the entry in the known
issues.
