use std::time::{Duration, SystemTime};

/// Configuration for restart policy with exponential backoff and retry limits.
#[derive(Debug, Clone)]
pub struct RestartPolicy {
    /// Backoff intervals in seconds: [1, 5, 30, 120]
    backoff_secs: Vec<u64>,
    /// Maximum restarts within a time window before giving up
    max_restarts_per_window: usize,
    /// Time window (in seconds) for counting restarts
    window_secs: u64,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            backoff_secs: vec![1, 5, 30, 120],
            max_restarts_per_window: 5,
            window_secs: 300, // 5 minutes
        }
    }
}

/// Tracks restart attempts to implement backoff and limits.
pub struct RestartTracker {
    policy: RestartPolicy,
    /// (timestamp, is_error) tuples for recent restarts
    attempts: Vec<(SystemTime, bool)>,
}

impl RestartTracker {
    pub fn new(policy: RestartPolicy) -> Self {
        Self {
            policy,
            attempts: Vec::new(),
        }
    }

    /// Clean up old attempts outside the time window.
    fn prune_old(&mut self) {
        let now = SystemTime::now();
        let window = Duration::from_secs(self.policy.window_secs);
        self.attempts
            .retain(|(timestamp, _)| {
                now.duration_since(*timestamp)
                    .map(|d| d < window)
                    .unwrap_or(true)
            });
    }

    /// Record a restart attempt. Returns `Ok(wait_duration)` if should retry,
    /// or `Err(reason)` if should give up.
    pub fn record_restart(
        &mut self,
        is_error: bool,
    ) -> Result<Option<Duration>, String> {
        self.prune_old();
        self.attempts.push((SystemTime::now(), is_error));

        // Count error restarts (not clean exits) in the current window
        let error_count = self.attempts.iter().filter(|(_, is_error)| *is_error).count();

        if error_count > self.policy.max_restarts_per_window {
            return Err(format!(
                "too many restart attempts ({}) in {} seconds",
                error_count, self.policy.window_secs
            ));
        }

        // Determine backoff based on restart count
        let restart_index = (error_count - 1).min(self.policy.backoff_secs.len() - 1);
        let wait_secs = self.policy.backoff_secs[restart_index];
        Ok(Some(Duration::from_secs(wait_secs)))
    }

    /// Record a clean exit (no backoff, no counting toward limits).
    pub fn record_clean_exit(&mut self) {
        self.attempts.clear();
    }

    /// Get the current backoff interval for the given restart attempt count.
    pub fn get_backoff(&self, restart_count: usize) -> Duration {
        let index = (restart_count - 1).min(self.policy.backoff_secs.len() - 1);
        Duration::from_secs(self.policy.backoff_secs[index])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_backoff_sequence() {
        let policy = RestartPolicy::default();
        let tracker = RestartTracker::new(policy);
        assert_eq!(tracker.get_backoff(1), Duration::from_secs(1));
        assert_eq!(tracker.get_backoff(2), Duration::from_secs(5));
        assert_eq!(tracker.get_backoff(3), Duration::from_secs(30));
        assert_eq!(tracker.get_backoff(4), Duration::from_secs(120));
        assert_eq!(tracker.get_backoff(5), Duration::from_secs(120)); // caps at max
    }

    #[test]
    fn test_restart_tracker_counts_errors() {
        let policy = RestartPolicy::default();
        let mut tracker = RestartTracker::new(policy);

        // First error: should suggest wait
        let result = tracker.record_restart(true);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), Some(Duration::from_secs(1)));

        // Second error: backoff increases
        let result = tracker.record_restart(true);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), Some(Duration::from_secs(5)));

        // Third error
        let result = tracker.record_restart(true);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), Some(Duration::from_secs(30)));
    }

    #[test]
    fn test_clean_exit_clears_attempts() {
        let policy = RestartPolicy::default();
        let mut tracker = RestartTracker::new(policy);

        tracker.record_restart(true).ok();
        tracker.record_restart(true).ok();
        tracker.record_clean_exit();

        // After clean exit, next error should start from first backoff
        let result = tracker.record_restart(true);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), Some(Duration::from_secs(1)));
    }

    #[test]
    fn test_exceeds_max_restarts() {
        let mut policy = RestartPolicy::default();
        policy.max_restarts_per_window = 3;

        let mut tracker = RestartTracker::new(policy);

        tracker.record_restart(true).ok();
        tracker.record_restart(true).ok();
        tracker.record_restart(true).ok();

        // Fourth error should fail
        let result = tracker.record_restart(true);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("too many restart"));
    }
}
