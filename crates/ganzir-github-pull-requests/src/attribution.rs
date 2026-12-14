//! Recognize what an App added by its account and GitHub's creation time.

use alloc::string::String;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// The outcome so far of a search for one item added since a point in time.
///
/// The caller offers only items whose content matches its write exactly.
pub(crate) struct Attribution {
    bot_id: u64,
    since: u64,
    found: Option<(u64, String)>,
}

/// More than one item could be the write, or one can't be dated.
pub(crate) struct Ambiguous;

impl Attribution {
    /// Starts a search from GitHub's Date, in Unix seconds, on a read before the write.
    pub(crate) fn new(bot_id: u64, since: u64) -> Self {
        Self {
            bot_id,
            since,
            found: None,
        }
    }

    /// Considers one item with matching content.
    ///
    /// An item created in the same second as the read counts as the write's.
    /// The write follows the read at once, so that is the usual case.
    pub(crate) fn consider(
        &mut self,
        id: u64,
        url: String,
        author: Option<u64>,
        created: Option<&str>,
    ) -> Result<(), Ambiguous> {
        if author != Some(self.bot_id) {
            return Ok(());
        }
        let created = created
            .and_then(|value| OffsetDateTime::parse(value, &Rfc3339).ok())
            .and_then(|value| u64::try_from(value.unix_timestamp()).ok())
            .ok_or(Ambiguous)?;
        if created < self.since {
            return Ok(());
        }
        if self.found.as_ref().is_some_and(|(other, _)| *other != id) {
            return Err(Ambiguous);
        }
        self.found = Some((id, url));
        Ok(())
    }

    /// Returns the ID and URL of the only match, if there was one.
    pub(crate) fn found(self) -> Option<(u64, String)> {
        self.found
    }
}
