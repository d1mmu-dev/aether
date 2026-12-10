//! Library domain logic: tags, fingerprints, scanning and friends. Never depends on axum.

pub mod artwork;
pub mod autotag;
pub mod delete;
pub mod fingerprint;
pub mod ingest;
pub mod jobs;
pub mod names;
pub mod organize;
pub mod resolve;
pub mod sandbox;
pub mod scan;
pub mod slskd;
pub mod slskd_config;
pub mod tags;
pub mod tagwrite;
pub mod transcode;
pub mod vote;
pub mod watch;
