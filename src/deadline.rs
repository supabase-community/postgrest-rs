//! The deadline of [`Postgrest::timeout`](crate::Postgrest::timeout).

use std::time::Duration;

use crate::clock;

/// The time by which a request must end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Deadline(clock::Instant);

impl Deadline {
    /// The deadline `timeout` from now. A timeout longer than a year is a
    /// year, as good as none, so that it still has a deadline: it replaces
    /// the timeout of a client passed to `with_client`.
    pub(crate) fn after(timeout: Duration) -> Option<Self> {
        const LONGEST: Duration = Duration::from_secs(365 * 86_400);
        let now = clock::Instant::now();
        now.checked_add(timeout.min(LONGEST)).map(Self)
    }

    /// The time left, zero once the deadline has passed.
    pub(crate) fn remaining(self) -> Duration {
        self.0.saturating_duration_since(clock::Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_very_long_timeout_is_a_year() {
        let left = Deadline::after(Duration::MAX).unwrap().remaining();
        let year = Duration::from_secs(365 * 86_400);
        assert!(
            left <= year && left > year - Duration::from_secs(60),
            "{left:?}"
        );
    }

    #[test]
    fn the_time_left_counts_down_to_zero() {
        let hour = Duration::from_secs(3600);
        let left = Deadline::after(hour).unwrap().remaining();
        assert!(
            left <= hour && left > hour - Duration::from_secs(60),
            "{left:?}"
        );

        assert_eq!(
            Deadline::after(Duration::ZERO).unwrap().remaining(),
            Duration::ZERO
        );
    }
}
