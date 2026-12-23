# lmfpd (offline Rust subset)

Pinned to `Ikaleio/dubias@567fb2bf8c381a30f5871a7311babc1530cb7492` (formerly `Ikaleio/lm-detector`), SDK 0.4.0, under the MIT license.

This subset retains upstream scoring, challenge generation, number parsing and paired-data validation. Vela owns networking, cancellation, request construction and verified updates; the SDK transport and remote loaders are omitted. `Detector::load_bytes` reads the compact bank and detector directly from memory.

The resource manifest pins scoring, challenge, codec and tokenizer algorithms independently of SDK transport changes. Bundles retain their data revision, the scoring files upstream had at it and its SDK version; one is used when this SDK reads its data, and marked compatible when those files are not the pinned ones or its SDK version is not the pinned one. Conformance fixtures compare the offline scorer with the original SDK on the paired data.

`scripts/sync-fingerprints.py` brings this directory, the manifest, the built-in bank and those fixtures to another upstream revision. `src/lib.rs` and `src/data.rs` are the two files changed here, merged with upstream's changes; every other file under `src/` is upstream's byte for byte, which a test holds against the manifest. `Cargo.toml` lists only what the offline subset uses.
