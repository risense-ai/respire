use super::RuntimeLibrary;
use crate::{
    review::{AuthorizedRecallSource, ReviewService},
    transport::local::LocalStore,
};

impl RuntimeLibrary<'_> {
    pub fn with_recall_review<T>(
        &self,
        store: &LocalStore,
        owner: &str,
        run: impl FnOnce(&ReviewService<'_>, &AuthorizedRecallSource) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let review = ReviewService::new(store, owner)?;
        let source = review.recall_source()?;
        let _scope = source.enter();
        run(&review, &source)
    }
}
