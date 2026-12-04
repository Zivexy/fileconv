//! flutter_rust_bridge entry crate.
//!
//! * `api`   – the only module scanned by the codegen (see /flutter_rust_bridge.yaml)
//! * `convert` – conversions between core types and bridge DTOs (not exposed to Dart)

pub mod api;
mod convert;

// Overwritten by `flutter_rust_bridge_codegen generate`.
mod frb_generated;
