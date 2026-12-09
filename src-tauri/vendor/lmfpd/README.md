# lmfpd (offline Rust subset)

Pinned to `Ikaleio/dubias@c111a9137e411293d4e1e34f75f2a73fb5c61896` (formerly `Ikaleio/lm-detector`), SDK 0.2.2, under the MIT license.

This subset retains upstream scoring, challenge generation, number parsing and paired-data validation. Vela owns networking, cancellation, request construction and verified updates; the SDK transport and remote loaders are omitted. `Detector::load_bytes` reads the compact bank and detector directly from memory.

The resource manifest pins scoring, challenge, codec and tokenizer algorithms independently of SDK transport changes. Bundles retain their data revision and are validated before activation. Conformance fixtures compare the offline scorer with the original SDK on the paired data.
