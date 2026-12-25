//! Finds the rule behind every column of a workbook by matching its values with the database.
//! `reg` prepares the workbook, `anchor` finds the row behind each line, `rows` the filter and the dates,
//! `solve` the rule of each column, `find` the verdicts and the mistakes.
mod anchor;
mod arith;
mod base;
pub mod cell;
mod dated;
mod explain;
mod find;
mod kids;
mod lab;
mod learn;
mod links;
pub mod mistakes;
mod names;
mod period;
pub mod reg;
mod rows;
mod scope;
mod sift;
mod solve;
mod store;
mod text;
mod weigh;
pub use explain::{expr as describe, pred as describe_pred};
pub use find::{find, find_in, name_of, Opts, Progress};
pub use sift::question;
pub use store::Store;
