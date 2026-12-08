//! Brings what a person has in another program over: its collections and environments, read
//! from that program's account and handed on as Postman's files (what rest-manager keeps).
//!
//! A source is a module with one `fetch`: it tells what it finds through a [`Sink`] as it goes,
//! so that what was brought stays when the rest fails or is stopped. No UI and nothing written:
//! the caller keeps what it is given. Today the one source is [`postman`].

pub mod postman;

use postman_collection::{Collection, Environment};
use std::sync::Arc;

/// What a migration tells as it goes.
#[derive(Debug)]
pub enum Event {
    /// The account was listed: this many are there, and this many of them are to be fetched
    /// (the rest the caller has already).
    Found { workspaces: usize, collections: usize, environments: usize, to_fetch: usize },
    Collection { data: Box<Collection>, workspace: String },
    Environment { data: Environment, workspace: String },
    /// One that could not be fetched, and why.
    Failed { name: String, error: String },
}

pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// What the caller has already, by the ids the source knows them by: these are not fetched again.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub collections: Vec<String>,
    pub environments: Vec<String>,
}
