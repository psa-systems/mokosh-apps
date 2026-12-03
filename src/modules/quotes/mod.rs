//! Quotes Module
//!
//! Client-side DTOs for quotes and their line items, plus the status
//! vocabulary and the action predicates that mirror the server's state
//! machine. Mirrors mokosh-server's `quotes` module shapes
//! for the sales-quote feature.

// SPEC-3.17.3: quote DTOs and the status helpers are re-exported from the module path.
mod models;

pub use models::*;
