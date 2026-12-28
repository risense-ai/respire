//! Operation receipts owned by the background worker and scoped to a live owner.
mod deepen;
pub(super) mod index_rebuild;
mod model_download;
pub(super) mod model_switch;
pub(super) mod organize_split;
mod routes;
mod state;
mod sync;
#[cfg(test)]
mod tests;

pub(super) use model_download::check_path as check_model_path;
pub(super) use routes::routes;
pub(crate) use sync::{DispatchSync, PendingSync};

#[cfg(test)]
pub(super) use state::check_receipts;

pub(super) mod backup_import;
