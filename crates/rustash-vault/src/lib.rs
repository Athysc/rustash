//! Encrypted credential vault (plan §8).
//!
//! Planned scope (TODO(phase-2)): `vault.bin` with LUKS-style keyslots
//! (OS keyring KEK by default, Argon2id recovery passphrase), XChaCha20-Poly1305
//! payload, atomic writes, `secrecy`/`zeroize` in memory, redacted `Debug`.
//!
//! Intentionally empty in Phase 0. No secret handling exists yet, so nothing
//! here can be relied on for storing credentials.
