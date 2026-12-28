#![cfg(test)]

//! Synthetic handoff used by app and command unit tests.
use super::fixture_local::{LocalStore, StoreScope};
use std::path::Path;

pub(crate) fn create(path: &Path, owner: &str) -> anyhow::Result<LocalStore> {
    let store = LocalStore::create_preview(path)?;
    let database = path.canonicalize()?;
    let profile = database.parent().unwrap().to_owned();
    let scope = StoreScope {
        installation: profile.clone(),
        profile,
        database,
        generation: uuid::Uuid::new_v4().to_string(),
        space: "parent".into(),
        owner: owner.into(),
    };
    store.install_store_scope(&scope, None)?;
    Ok(store)
}
