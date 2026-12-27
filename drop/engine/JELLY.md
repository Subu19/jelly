LocalSend's engine, `packages/core` of https://github.com/localsend/localsend
at `v1.19.1` (e81861cbb444a423a86262b2731c917ba7ed2eaf), Apache 2.0, unchanged
but for its tests, which stay there.

A copy, because Cargo would fetch the whole repository with Flutter in it, on
every computer that updates Jelly. To update: replace `Cargo.toml`, `src`,
`assets`, `examples` and `LICENSE` with those of a newer tag, name it here, and
test with a phone. Do not edit it: what we need differently goes in
`../src/engine.rs`.
