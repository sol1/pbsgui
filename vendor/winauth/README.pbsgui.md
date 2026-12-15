# Windows authentication dependency patch

This is the published `winauth` 0.0.5 source from crates.io, corresponding to
upstream commit `8f0679623d841a500928e6e6a06323c954ff993c` in
https://github.com/steffengy/winauth-rs (`winauth/`). The registry archive SHA-256 is
`0e03c9d0fde636447315ff38695b14c85c6ccc738ade05a400a3ce568a557021`.
The upstream MIT and Apache licenses are included unchanged.

The only runtime change is the manifest dependency from `rand` 0.7 to patched
0.8.8, removing RUSTSEC-2026-0097 without changing NTLM/Windows SSPI behavior.
The `thread_rng().fill_bytes()` calls retain their cryptographic RNG semantics.
The Rust source is unchanged. Unused HTTP examples and their old development
dependencies are omitted; the library's original unit tests remain.

The workspace applies this through `[patch.crates-io]`. Replace the patch with a
maintained upstream release when one offers the same fix. Do not remove Windows
integrated authentication or ignore the advisory instead.

Run the portable unit tests on Linux with `cargo test --locked -p winauth --lib`.
Windows tests requiring a real password, SPN or domain are separate integration
tests and require a suitable test environment; no credentials are supplied by CI.
