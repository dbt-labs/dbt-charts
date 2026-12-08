//! Python's behavior as the label and display-text expressions of board text reach it, kept where
//! the engine's own laws are not: the object model of a decoded cell (`py_cell`), Python's
//! ordering, `str` and operator rewrites (`py_order`, `py_arith`), `Decimal` arithmetic
//! (`py_decimal`) and jinja2's text filters (`py_text`). minijinja answers each of these its own
//! way, so these modules answer them as CPython and jinja2 do.
//!
//! parity: deleted at render Phase 5 (delete), when production's Python label evaluation is gone
//! and the board-text laws these modules pin are stated by Rust-owned goldens.

pub mod py_arith;
pub mod py_cell;
pub mod py_decimal;
pub mod py_order;
pub mod py_text;
