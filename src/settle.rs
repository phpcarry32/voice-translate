//! Decides when recognised text and its translation have stopped changing, so
//! that the final text is inserted exactly once.

use std::time::{Duration, Instant};

const SOURCE_QUIET: Duration = Duration::from_millis(700);
const RESULT_QUIET: Duration = Duration::from_millis(600);
/// How long to wait for a new translation after the source changed before the
/// existing one is taken to be the answer.
const STALE_RESULT: Duration = Duration::from_millis(3000);

#[derive(Debug)]
struct Watched {
    text: String,
    changed: Instant,
}

impl Watched {
    fn feed(&mut self, text: &str, now: Instant) {
        let text = text.trim();
        if text != self.text {
            text.clone_into(&mut self.text);
            self.changed = now;
        }
    }

    fn quiet(&self, now: Instant) -> Duration {
        now.duration_since(self.changed)
    }
}

#[derive(Debug)]
pub struct Settler {
    needs_translation: bool,
    source: Watched,
    result: Watched,
}

impl Settler {
    pub fn new(needs_translation: bool, now: Instant) -> Self {
        let empty = || Watched {
            text: String::new(),
            changed: now,
        };
        Self {
            needs_translation,
            source: empty(),
            result: empty(),
        }
    }

    /// Records what the page shows now.
    pub fn feed(&mut self, source: &str, translation: &str, busy: bool, now: Instant) {
        self.source.feed(source, now);
        self.result.feed(translation, now);
        if busy || is_partial(translation, source) {
            self.result.changed = now;
        }
    }

    /// How long the recognised text has been the same.
    pub fn source_quiet(&self, now: Instant) -> Duration {
        self.source.quiet(now)
    }

    pub fn source(&self) -> &str {
        &self.source.text
    }

    /// The text to insert, once it is complete.
    pub fn settled(&self, now: Instant) -> Option<&str> {
        if self.source.text.is_empty() || self.source.quiet(now) < SOURCE_QUIET {
            return None;
        }
        if !self.needs_translation {
            return Some(&self.source.text);
        }
        if self.result.text.is_empty() || self.result.quiet(now) < RESULT_QUIET {
            return None;
        }
        let fresh = self.result.changed > self.source.changed;
        (fresh || self.source.quiet(now) >= STALE_RESULT).then_some(&self.result.text)
    }
}

/// Google shows dots behind a translation that is still being produced.
fn is_partial(translation: &str, source: &str) -> bool {
    let dots = |s: &str| s.trim_end().ends_with("...") || s.trim_end().ends_with('…');
    dots(translation) && !dots(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clock(Instant);
    impl Clock {
        fn ms(&self, n: u64) -> Instant {
            self.0 + Duration::from_millis(n)
        }
    }

    fn setup(translate: bool) -> (Clock, Settler) {
        let c = Clock(Instant::now());
        let s = Settler::new(translate, c.0);
        (c, s)
    }

    #[test]
    fn source_only_waits_for_quiet() {
        let (c, mut s) = setup(false);
        assert_eq!(s.settled(c.ms(9000)), None, "empty never settles");
        s.feed("আমি", "", false, c.ms(9000));
        s.feed("আমি চা", "", false, c.ms(9400));
        assert_eq!(s.settled(c.ms(9800)), None);
        s.feed(" আমি চা ", "ignored", false, c.ms(10000));
        assert_eq!(s.settled(c.ms(10200)), Some("আমি চা"));
    }

    #[test]
    fn stale_translation_is_not_taken_for_the_new_source() {
        let (c, mut s) = setup(true);
        s.feed("I want", "আমি চাই", false, c.ms(0));
        s.feed("I want tea", "আমি চাই", false, c.ms(1000));
        assert_eq!(s.settled(c.ms(2500)), None, "translation predates source");
        s.feed("I want tea", "আমি চা চাই", false, c.ms(2600));
        assert_eq!(s.settled(c.ms(2700)), None);
        assert_eq!(s.settled(c.ms(3300)), Some("আমি চা চাই"));
    }

    #[test]
    fn unchanged_translation_is_accepted_eventually() {
        let (c, mut s) = setup(true);
        s.feed("ok", "ঠিক আছে", false, c.ms(0));
        s.feed("OK", "ঠিক আছে", false, c.ms(100));
        assert_eq!(s.settled(c.ms(2000)), None);
        assert_eq!(s.settled(c.ms(3200)), Some("ঠিক আছে"));
    }

    #[test]
    fn partial_or_busy_does_not_settle() {
        let (c, mut s) = setup(true);
        s.feed("আমি চাই", "", false, c.ms(1));
        s.feed("আমি চাই", "I want...", false, c.ms(100));
        s.feed("আমি চাই", "I want...", false, c.ms(5000));
        assert_eq!(s.settled(c.ms(5100)), None);
        s.feed("আমি চাই", "I want", true, c.ms(6000));
        assert_eq!(s.settled(c.ms(6300)), None);
        s.feed("আমি চাই", "I want", false, c.ms(6400));
        assert_eq!(s.settled(c.ms(6700)), Some("I want"));
    }

    #[test]
    fn dots_that_were_spoken_are_fine() {
        assert!(!is_partial("Well...", "আচ্ছা..."));
        assert!(is_partial("Well…", "আচ্ছা"));
    }
}
