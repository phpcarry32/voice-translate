//! Decides when recognised text and its translation have stopped changing, so
//! that the final text is inserted exactly once.

use std::time::{Duration, Instant};

const SOURCE_QUIET: Duration = Duration::from_millis(700);
const RESULT_QUIET: Duration = Duration::from_millis(600);
/// The page needs a moment to show the answer it received.
const ANSWER_SHOWN: Duration = Duration::from_millis(400);
/// When the page does not reveal what it was answered, the translation shown
/// this long after the last word is taken to be complete.
const UNKNOWN_ANSWER: Duration = Duration::from_millis(3000);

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

/// What the page is doing with the text.
#[derive(Debug, Clone, Copy, Default)]
pub struct Page {
    /// It shows that it is translating.
    pub busy: bool,
    /// It has received the translation of exactly the text it shows.
    pub answered: bool,
}

#[derive(Debug)]
pub struct Settler {
    needs_translation: bool,
    source: Watched,
    result: Watched,
    answered: Option<Instant>,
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
            answered: None,
        }
    }

    /// Records what the page shows now.
    pub fn feed(&mut self, source: &str, translation: &str, page: Page, now: Instant) {
        self.source.feed(source, now);
        self.result.feed(translation, now);
        if page.busy || is_partial(translation, source) {
            self.result.changed = now;
        }
        self.answered = match (page.answered, self.answered) {
            (true, since) => since.or(Some(now)),
            _ => None,
        };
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
        // A translation that came after the last word may still be a late one
        // for the words before it.
        let answered = self
            .answered
            .is_some_and(|t| now.duration_since(t) >= ANSWER_SHOWN);
        (answered || self.source.quiet(now) >= UNKNOWN_ANSWER).then_some(&self.result.text)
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

    const IDLE: Page = Page {
        busy: false,
        answered: false,
    };
    const BUSY: Page = Page { busy: true, ..IDLE };
    const ANSWERED: Page = Page {
        answered: true,
        ..IDLE
    };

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
        s.feed("আমি", "", IDLE, c.ms(9000));
        s.feed("আমি চা", "", IDLE, c.ms(9400));
        assert_eq!(s.settled(c.ms(9800)), None);
        s.feed(" আমি চা ", "ignored", IDLE, c.ms(10000));
        assert_eq!(s.settled(c.ms(10200)), Some("আমি চা"));
    }

    #[test]
    fn late_answer_to_half_the_sentence_is_not_taken() {
        let (c, mut s) = setup(true);
        s.feed("I want", "", IDLE, c.ms(0));
        s.feed("I want tea", "", IDLE, c.ms(1000));
        s.feed("I want tea", "আমি চাই", IDLE, c.ms(1200));
        assert_eq!(s.settled(c.ms(2500)), None, "answers the first half");
        s.feed("I want tea", "আমি চাই", ANSWERED, c.ms(2550));
        s.feed("I want tea", "আমি চা চাই", ANSWERED, c.ms(2600));
        assert_eq!(s.settled(c.ms(2700)), None);
        assert_eq!(s.settled(c.ms(3300)), Some("আমি চা চাই"));
    }

    #[test]
    fn a_new_word_needs_a_new_answer() {
        let (c, mut s) = setup(true);
        s.feed("ok", "ঠিক আছে", ANSWERED, c.ms(0));
        s.feed("ok then", "ঠিক আছে", IDLE, c.ms(100));
        assert_eq!(s.settled(c.ms(2000)), None);
        // The same translation again: only the answer tells that it is done.
        s.feed("ok then", "ঠিক আছে", ANSWERED, c.ms(2100));
        assert_eq!(s.settled(c.ms(2600)), Some("ঠিক আছে"));
    }

    #[test]
    fn unchanged_translation_is_accepted_eventually() {
        let (c, mut s) = setup(true);
        s.feed("ok", "ঠিক আছে", IDLE, c.ms(0));
        s.feed("OK", "ঠিক আছে", IDLE, c.ms(100));
        assert_eq!(s.settled(c.ms(2000)), None);
        assert_eq!(s.settled(c.ms(3200)), Some("ঠিক আছে"));
    }

    #[test]
    fn partial_or_busy_does_not_settle() {
        let (c, mut s) = setup(true);
        s.feed("আমি চাই", "", IDLE, c.ms(1));
        s.feed("আমি চাই", "I want...", IDLE, c.ms(100));
        s.feed("আমি চাই", "I want...", IDLE, c.ms(5000));
        assert_eq!(s.settled(c.ms(5100)), None);
        s.feed("আমি চাই", "I want", BUSY, c.ms(6000));
        assert_eq!(s.settled(c.ms(6300)), None);
        s.feed("আমি চাই", "I want", IDLE, c.ms(6400));
        assert_eq!(s.settled(c.ms(7100)), Some("I want"));
    }

    #[test]
    fn dots_that_were_spoken_are_fine() {
        assert!(!is_partial("Well...", "আচ্ছা..."));
        assert!(is_partial("Well…", "আচ্ছা"));
    }
}
