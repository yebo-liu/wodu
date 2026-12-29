//! Document parsing and data structures module
//!
//! This module provides functionality for parsing Microsoft Word (.docx) documents
//! and converting them into a structured representation.
//!
//! During refactoring: Incrementally extracting modules

pub mod annotate;
pub(crate) mod cleanup;
pub mod convert;
pub mod formats;
pub mod highlight;
pub(crate) mod io;
pub(crate) mod loader;
pub mod markdown;
pub mod models;
pub(crate) mod parsing;
pub mod plain;
pub mod query;
pub mod view;

// Re-export all models and query functions
pub use models::*;
pub use query::*;

// Re-export main document loading function
pub use loader::load_document;
