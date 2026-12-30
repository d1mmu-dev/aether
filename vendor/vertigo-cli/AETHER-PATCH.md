# vertigo-cli 0.14.5, patched for Aether

Copied from crates.io `vertigo-cli` 0.14.5 (upstream git `e3732ba14b3c2b3938154fb659c55e71ecb167f9`,
`crates/vertigo-cli`), used through `[patch.crates-io]` in the workspace `Cargo.toml`.

The only change (D-407) is in `src/serve/server_state.rs`, between the `Aether patch` markers,
plus its re-export in `src/serve/mod.rs`: `precompile` writes the compiled SSR module to a file
and `use_precompiled` makes the server load that file instead of compiling the wasm in process.
Aether compiles in a short-lived child process, so Cranelift's peak heap is not kept by the
long-running hub (about 100 MB less RSS on a 4-core host).

To upgrade vertigo-cli: copy the new release here, re-apply the marked block, or drop this
directory if upstream gains an equivalent option.
