//! What the widget is doing. Pure logic: events go in, effects come out.

use crate::mode::Mode;
use std::collections::VecDeque;

const HISTORY: usize = 10;

/// Opaque identity of the window that had focus when recording started.
pub type Target = isize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    ChromeMissing,
    ChromeFailed,
    ChromeClosed,
    NoMicrophone,
    ChosenMicMissing,
    MicBlockedBySystem,
    /// macOS wants the user to allow typing into other apps.
    TypingBlocked,
    MicBlockedInChrome,
    NoSpeech,
    Offline,
    PageChanged,
    TranslationTimeout,
}

impl Problem {
    pub fn title(self) -> &'static str {
        match self {
            Problem::ChromeMissing => "Google Chrome not found",
            Problem::ChromeFailed => "Chrome did not start",
            Problem::ChromeClosed => "The Chrome window was closed",
            Problem::NoMicrophone => "No microphone found",
            Problem::ChosenMicMissing => "Microphone not connected",
            Problem::MicBlockedBySystem if cfg!(windows) => "Windows blocks the microphone",
            Problem::MicBlockedBySystem => "Microphone not allowed yet",
            Problem::TypingBlocked => "Typing not allowed yet",
            Problem::MicBlockedInChrome => "Voice input did not start",
            Problem::NoSpeech => "No speech heard",
            Problem::Offline => "No internet connection",
            Problem::PageChanged => "Google changed its page",
            Problem::TranslationTimeout => "No translation arrived",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Problem::ChromeMissing => "Install Google Chrome, then try again.",
            Problem::ChromeFailed => "Restart the computer or reinstall Chrome.",
            Problem::ChromeClosed => "Press the microphone to open it again.",
            Problem::NoMicrophone => "Connect a microphone and try again.",
            Problem::ChosenMicMissing => "Connect it, or choose another one in the settings.",
            Problem::MicBlockedBySystem if cfg!(windows) => {
                "Allow desktop apps in Windows privacy settings."
            }
            Problem::MicBlockedBySystem => {
                "Turn on Voice Translate under Privacy & Security, Microphone."
            }
            Problem::TypingBlocked => {
                "Turn on Voice Translate under Privacy & Security, Accessibility."
            }
            Problem::MicBlockedInChrome => "Another app may be using the microphone.",
            Problem::NoSpeech => "Check the microphone in the settings.",
            Problem::Offline => "Check your connection and try again.",
            Problem::PageChanged => "Voice Translate may need an update.",
            Problem::TranslationTimeout => "Check your connection and try again.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ready,
    /// Chrome or the page is loading; the microphone is not live yet.
    Starting,
    /// The page reports that voice input is on.
    Listening,
    Translating,
    /// The text was sent to the target window.
    Added,
    /// The text is ready but was not typed anywhere.
    Held,
    /// Google shows a page that only the user may answer.
    Attention,
    Error(Problem),
}

impl Phase {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Phase::Starting | Phase::Listening | Phase::Translating | Phase::Attention
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    Starting,
    Attention,
    Listening,
    Live { source: String, translation: String },
    Translating,
    Final { source: String, text: String },
    Failed(Problem),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Microphone button, hotkey or tray command.
    Toggle(Option<Target>),
    /// The stop shortcut: finishes a recording, does nothing otherwise.
    Stop,
    Cancel,
    SetMode(Mode),
    /// Something the browser engine reported, with the session it belongs to.
    Engine(u64, EngineEvent),
    /// Result of an [`Effect::Insert`].
    Inserted(bool),
    /// The user copied the text.
    Copied,
    /// The success message was visible long enough.
    Dismiss,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Start { session: u64, mode: Mode },
    Stop,
    Cancel,
    Insert { text: String, target: Target },
    SaveMode(Mode),
}

#[derive(Debug)]
pub struct Machine {
    pub phase: Phase,
    pub mode: Mode,
    /// Live recognised text.
    pub source: String,
    /// Live or final output.
    pub output: String,
    session: u64,
    target: Option<Target>,
    history: VecDeque<String>,
}

impl Machine {
    pub fn new(mode: Mode) -> Self {
        Self {
            phase: Phase::Ready,
            mode,
            source: String::new(),
            output: String::new(),
            session: 0,
            target: None,
            history: VecDeque::new(),
        }
    }

    /// Most recent first. Lives in memory only.
    pub fn history(&self) -> impl ExactSizeIterator<Item = &str> {
        self.history.iter().map(String::as_str)
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    pub fn last_text(&self) -> Option<&str> {
        self.history.front().map(String::as_str)
    }

    pub fn handle(&mut self, event: Event) -> Option<Effect> {
        match event {
            Event::Toggle(target) => match self.phase {
                Phase::Listening => {
                    self.phase = Phase::Translating;
                    Some(Effect::Stop)
                }
                Phase::Starting | Phase::Attention => self.cancel(),
                Phase::Translating => None,
                _ => {
                    self.session += 1;
                    self.target = target;
                    self.source.clear();
                    self.output.clear();
                    self.phase = Phase::Starting;
                    Some(Effect::Start {
                        session: self.session,
                        mode: self.mode,
                    })
                }
            },
            Event::Stop if self.phase == Phase::Listening => {
                self.phase = Phase::Translating;
                Some(Effect::Stop)
            }
            Event::Stop => None,
            Event::Cancel => self.phase.is_active().then(|| self.cancel()).flatten(),
            Event::SetMode(mode) => {
                // Changing languages half way would mix two recordings.
                if self.phase.is_active() || mode == self.mode {
                    return None;
                }
                self.mode = mode;
                self.phase = Phase::Ready;
                Some(Effect::SaveMode(mode))
            }
            Event::Engine(session, event) => {
                if session != self.session || !self.phase.is_active() {
                    return None;
                }
                self.engine(event)
            }
            Event::Inserted(ok) => {
                if self.phase == Phase::Translating {
                    self.phase = if ok { Phase::Added } else { Phase::Held };
                }
                None
            }
            Event::Copied => {
                // Copied text is no longer waiting, so the next press records.
                if self.phase == Phase::Held {
                    self.phase = Phase::Ready;
                }
                None
            }
            Event::Dismiss => {
                if self.phase == Phase::Added {
                    self.phase = Phase::Ready;
                }
                None
            }
        }
    }

    fn cancel(&mut self) -> Option<Effect> {
        self.phase = Phase::Ready;
        self.source.clear();
        self.output.clear();
        // Whatever the engine still reports belongs to the old session.
        self.session += 1;
        Some(Effect::Cancel)
    }

    fn engine(&mut self, event: EngineEvent) -> Option<Effect> {
        match event {
            EngineEvent::Starting => self.phase = Phase::Starting,
            EngineEvent::Attention => self.phase = Phase::Attention,
            EngineEvent::Listening => {
                if self.phase != Phase::Translating {
                    self.phase = Phase::Listening;
                }
            }
            EngineEvent::Live {
                source,
                translation,
            } => {
                self.source = source;
                self.output = translation;
            }
            EngineEvent::Translating => self.phase = Phase::Translating,
            EngineEvent::Final { source, text } => {
                self.phase = Phase::Translating;
                self.source = source;
                self.output.clone_from(&text);
                self.history.push_front(text.clone());
                self.history.truncate(HISTORY);
                match self.target {
                    Some(target) => return Some(Effect::Insert { text, target }),
                    None => self.phase = Phase::Held,
                }
            }
            EngineEvent::Failed(p) => self.phase = Phase::Error(p),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(target: Option<Target>) -> Machine {
        let mut m = Machine::new(Mode::EnBn);
        assert_eq!(
            m.handle(Event::Toggle(target)),
            Some(Effect::Start {
                session: 1,
                mode: Mode::EnBn
            })
        );
        assert_eq!(m.phase, Phase::Starting);
        m
    }

    fn fin(text: &str) -> EngineEvent {
        EngineEvent::Final {
            source: "hi".into(),
            text: text.into(),
        }
    }

    #[test]
    fn happy_path_inserts_once() {
        let mut m = started(Some(7));
        m.handle(Event::Engine(1, EngineEvent::Listening));
        assert_eq!(m.phase, Phase::Listening);
        assert_eq!(m.handle(Event::Toggle(Some(9))), Some(Effect::Stop));
        assert_eq!(m.phase, Phase::Translating);
        assert_eq!(m.handle(Event::Toggle(Some(9))), None);
        assert_eq!(
            m.handle(Event::Engine(1, fin("হাই"))),
            Some(Effect::Insert {
                text: "হাই".into(),
                target: 7
            }),
            "types into the window from the start of the recording"
        );
        m.handle(Event::Inserted(true));
        assert_eq!(m.phase, Phase::Added);
        assert_eq!(m.handle(Event::Engine(1, fin("again"))), None);
        m.handle(Event::Dismiss);
        assert_eq!(m.phase, Phase::Ready);
        assert_eq!(m.last_text(), Some("হাই"));
    }

    #[test]
    fn stop_key_only_finishes_a_recording() {
        let mut m = started(Some(7));
        assert_eq!(m.handle(Event::Stop), None);
        assert_eq!(m.phase, Phase::Starting);
        m.handle(Event::Engine(1, EngineEvent::Listening));
        assert_eq!(m.handle(Event::Stop), Some(Effect::Stop));
        assert_eq!(m.handle(Event::Stop), None);
        assert_eq!(m.phase, Phase::Translating);
        m.handle(Event::Cancel);
        assert_eq!(m.handle(Event::Stop), None);
        assert_eq!(m.phase, Phase::Ready);
    }

    #[test]
    fn text_is_held_when_it_cannot_be_typed() {
        let mut m = started(Some(7));
        m.handle(Event::Engine(1, fin("x")));
        m.handle(Event::Inserted(false));
        assert_eq!((m.phase, m.output.as_str()), (Phase::Held, "x"));
        m.handle(Event::Dismiss);
        assert_eq!(m.phase, Phase::Held, "stays until the user acts");
        m.handle(Event::Copied);
        assert_eq!((m.phase, m.output.as_str()), (Phase::Ready, "x"));

        let mut m = started(None);
        assert_eq!(m.handle(Event::Engine(1, fin("x"))), None);
        assert_eq!(m.phase, Phase::Held);
    }

    #[test]
    fn cancelled_session_cannot_type() {
        let mut m = started(Some(7));
        m.handle(Event::Engine(1, EngineEvent::Listening));
        assert_eq!(m.handle(Event::Cancel), Some(Effect::Cancel));
        assert_eq!(m.handle(Event::Engine(1, fin("late"))), None);
        assert_eq!(m.phase, Phase::Ready);
        m.handle(Event::Toggle(Some(7)));
        assert_eq!(m.handle(Event::Engine(1, fin("late"))), None);
        assert_eq!(m.phase, Phase::Starting);
        assert_eq!(m.history().len(), 0);
    }

    #[test]
    fn mode_is_locked_while_active() {
        let mut m = started(None);
        assert_eq!(m.handle(Event::SetMode(Mode::BnEn)), None);
        m.handle(Event::Engine(1, EngineEvent::Failed(Problem::Offline)));
        assert_eq!(m.phase, Phase::Error(Problem::Offline));
        assert_eq!(
            m.handle(Event::SetMode(Mode::BnEn)),
            Some(Effect::SaveMode(Mode::BnEn))
        );
        assert_eq!(m.phase, Phase::Ready);
    }

    #[test]
    fn retry_after_error_and_attention_flow() {
        let mut m = started(Some(1));
        m.handle(Event::Engine(1, EngineEvent::Attention));
        assert_eq!(m.phase, Phase::Attention);
        m.handle(Event::Engine(1, EngineEvent::Starting));
        m.handle(Event::Engine(1, EngineEvent::Failed(Problem::NoSpeech)));
        assert!(matches!(
            m.handle(Event::Toggle(Some(1))),
            Some(Effect::Start { .. })
        ));
    }

    #[test]
    fn history_is_bounded() {
        let mut m = Machine::new(Mode::BnBn);
        for i in 1..=15u64 {
            m.handle(Event::Toggle(None));
            m.handle(Event::Engine(i, fin(&i.to_string())));
        }
        assert_eq!(m.history().len(), HISTORY);
        assert_eq!(m.last_text(), Some("15"));
    }
}
