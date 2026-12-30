//! Where everything is. Pure geometry in device independent pixels, shared by
//! drawing and hit testing.

use crate::{
    mode::Mode,
    settings::{PILL_H, PILL_W},
    state::{Phase, Problem},
};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn center(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn inset(self, by: f32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            (self.w - 2.0 * by).max(0.0),
            (self.h - 2.0 * by).max(0.0),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Finish,
    Cancel,
    Copy,
    Retry,
    GetChrome,
    MicSettings,
    Update,
    Later,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Finish => "Finish",
            Action::Cancel => "Cancel",
            Action::Copy => "Copy text",
            Action::Retry => "Try again",
            Action::GetChrome => "Get Chrome",
            Action::MicSettings => "Open settings",
            Action::Update => "Update now",
            Action::Later => "Later",
        }
    }
}

/// Buttons that make sense in a phase.
pub fn actions(phase: Phase, has_text: bool, update: bool) -> Vec<Action> {
    let mut a = Vec::new();
    match phase {
        Phase::Listening => a.extend([Action::Finish, Action::Cancel]),
        Phase::Starting | Phase::Translating | Phase::Attention => a.push(Action::Cancel),
        Phase::Error(p) => {
            match p {
                Problem::ChromeMissing => a.push(Action::GetChrome),
                Problem::MicBlockedByWindows => a.push(Action::MicSettings),
                _ => {}
            }
            a.push(Action::Retry);
        }
        Phase::Ready | Phase::Added | Phase::Held => {
            if phase == Phase::Held && has_text {
                a.push(Action::Copy);
            } else if phase == Phase::Ready && update {
                a.push(Action::Update);
                a.push(Action::Later);
            }
        }
    }
    a
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    OnTop,
    SpaceAfter,
    Autostart,
    AutoUpdate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Mic,
    Mode(Mode),
    Pin,
    Compact,
    Settings,
    Hide,
    Expand,
    Back,
    Action(Action),
    StartKey,
    StopKey,
    Microphone,
    Opacity,
    Switch(Switch),
    Update,
    Recent(usize),
}

pub type Hits = Vec<(Hit, Rect)>;

pub fn hit(hits: &Hits, x: f32, y: f32) -> Option<Hit> {
    hits.iter()
        .rev()
        .find(|(_, r)| r.contains(x, y))
        .map(|(h, _)| *h)
}

const PAD: f32 = 14.0;
const BUTTON: f32 = 24.0;

/// The widget: a round microphone on the left, state and text beside it, and
/// one slim row below for the languages or for what can be done right now.
#[derive(Debug)]
pub struct Panel {
    pub mic: Rect,
    pub status: Rect,
    /// Level meter, at the right end of the status line.
    pub wave: Rect,
    pub text: Rect,
    /// The language row, when no action takes its place.
    pub modes: Option<Rect>,
    pub hits: Hits,
}

fn buttons(right: f32, y: f32, all: &[Hit], hits: &mut Hits) {
    let mut x = right;
    for h in all.iter().rev() {
        x -= BUTTON;
        hits.push((*h, Rect::new(x, y, BUTTON, BUTTON)));
    }
}

pub fn panel(w: f32, h: f32, actions: &[Action]) -> Panel {
    let mut hits = Vec::new();
    let row_h = 28.0;
    let row = Rect::new(PAD, h - PAD - row_h + 2.0, w - 2.0 * PAD, row_h);
    let top = Rect::new(PAD, PAD - 2.0, w - 2.0 * PAD, row.y - 10.0 - (PAD - 2.0));

    let d = top.h.min(w * 0.26).clamp(52.0, 112.0);
    let mic = Rect::new(PAD, top.y + (top.h - d) / 2.0, d, d);
    hits.push((Hit::Mic, mic));

    let x = mic.x + d + 14.0;
    let line = 24.0;
    let right = w - PAD + 4.0;
    // The text block is centred on the microphone.
    let text_h = (top.h - line).clamp(36.0, 170.0);
    let y = top.y + (top.h - line - text_h).max(0.0) / 2.0;
    buttons(
        right,
        y,
        &[Hit::Settings, Hit::Pin, Hit::Compact, Hit::Hide],
        &mut hits,
    );
    let wave = Rect::new(right - 4.0 * BUTTON, y, 4.0 * BUTTON - 4.0, line);
    let status = Rect::new(x, y, wave.x - x - 4.0, line);
    let text = Rect::new(x, y + line, w - PAD - x, text_h);

    let n = actions.len() as f32;
    if actions.is_empty() {
        let seg = row.w / 3.0;
        for (i, m) in Mode::ALL.into_iter().enumerate() {
            let r = Rect::new(row.x + seg * i as f32, row.y, seg, row.h);
            hits.push((Hit::Mode(m), r));
        }
    } else {
        let bw = (row.w - 8.0 * (n - 1.0)) / n;
        for (i, a) in actions.iter().enumerate() {
            let r = Rect::new(row.x + (bw + 8.0) * i as f32, row.y, bw, row.h);
            hits.push((Hit::Action(*a), r));
        }
    }

    Panel {
        mic,
        status,
        wave,
        text,
        modes: actions.is_empty().then_some(row),
        hits,
    }
}

#[derive(Debug)]
pub struct SettingsPage {
    pub title: Rect,
    /// Label area of each row, in the order of [`SETTINGS_ROWS`].
    pub rows: Vec<(Hit, Rect)>,
    pub recent_title: Rect,
    pub hits: Hits,
}

pub const SETTINGS_ROWS: [Hit; 9] = [
    Hit::StartKey,
    Hit::StopKey,
    Hit::Microphone,
    Hit::Switch(Switch::SpaceAfter),
    Hit::Opacity,
    Hit::Switch(Switch::OnTop),
    Hit::Switch(Switch::Autostart),
    Hit::Switch(Switch::AutoUpdate),
    Hit::Update,
];

pub fn settings_page(w: f32, h: f32, recent: usize) -> SettingsPage {
    let mut hits = Vec::new();
    buttons(w - PAD + 4.0, 12.0, &[Hit::Back], &mut hits);
    let title = Rect::new(PAD, 12.0, w - 2.0 * PAD - BUTTON, BUTTON);
    let mut y = 42.0;
    let row_h = 32.0;
    let mut rows = Vec::new();
    for row in SETTINGS_ROWS {
        let r = Rect::new(PAD, y, w - 2.0 * PAD, row_h);
        let control = match row {
            Hit::Switch(_) => Rect::new(r.x + r.w - 36.0, y + 6.0, 36.0, 20.0),
            _ => Rect::new(r.x + r.w - 150.0, y + 3.0, 150.0, 26.0),
        };
        rows.push((row, r));
        hits.push((row, control));
        y += row_h;
    }
    let recent_title = Rect::new(PAD, y + 4.0, w - 2.0 * PAD, 20.0);
    y += 27.0;
    for i in 0..recent {
        if y + 24.0 > h - 8.0 {
            break;
        }
        hits.push((Hit::Recent(i), Rect::new(PAD, y, w - 2.0 * PAD, 24.0)));
        y += 26.0;
    }
    SettingsPage {
        title,
        rows,
        recent_title,
        hits,
    }
}

#[derive(Debug)]
pub struct Pill {
    pub mic: Rect,
    pub status: Rect,
    pub hits: Hits,
}

pub fn pill() -> Pill {
    let d = PILL_H - 12.0;
    let mic = Rect::new(6.0, 6.0, d, d);
    let expand = Rect::new(PILL_W - 8.0 - 26.0, (PILL_H - 26.0) / 2.0, 26.0, 26.0);
    let x = mic.x + d + 10.0;
    Pill {
        mic,
        status: Rect::new(x, 0.0, expand.x - x - 4.0, PILL_H),
        hits: vec![(Hit::Mic, mic), (Hit::Expand, expand)],
    }
}

/// Which edges a point grabs for resizing: -1, 0 or 1 on each axis.
pub fn edge(x: f32, y: f32, w: f32, h: f32) -> (i32, i32) {
    const GRIP: f32 = 7.0;
    const CORNER: f32 = 18.0;
    let side = |p: f32, len: f32, grip: f32| {
        if p < grip {
            -1
        } else if p >= len - grip {
            1
        } else {
            0
        }
    };
    let near = (side(x, w, CORNER), side(y, h, CORNER));
    let on = (side(x, w, GRIP), side(y, h, GRIP));
    match (near, on) {
        // A corner: near both edges and on at least one of them.
        ((nx, ny), (ox, oy)) if nx != 0 && ny != 0 && (ox != 0 || oy != 0) => (nx, ny),
        _ => on,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::*;

    const SIZES: [(f32, f32); 5] = [
        (MIN_W, MIN_H),
        (DEFAULT_W, DEFAULT_H),
        (MAX_W, MAX_H),
        (MAX_W, MIN_H),
        (MIN_W, MAX_H),
    ];

    fn apart(a: Rect, b: Rect) -> bool {
        a.x + a.w <= b.x + 0.01
            || b.x + b.w <= a.x + 0.01
            || a.y + a.h <= b.y + 0.01
            || b.y + b.h <= a.y + 0.01
    }

    fn check(rects: &[Rect], w: f32, h: f32) {
        for (i, a) in rects.iter().enumerate() {
            assert!(a.w > 0.0 && a.h > 0.0, "{a:?} at {w}x{h}");
            assert!(
                a.x >= 0.0 && a.y >= 0.0 && a.x + a.w <= w && a.y + a.h <= h,
                "{a:?} leaves {w}x{h}"
            );
            for b in &rects[i + 1..] {
                assert!(apart(*a, *b), "{a:?} overlaps {b:?} at {w}x{h}");
            }
        }
    }

    #[test]
    fn panel_never_overlaps() {
        for (w, h) in SIZES {
            for acts in [
                vec![],
                vec![Action::Cancel],
                vec![Action::GetChrome, Action::Retry],
            ] {
                let p = panel(w, h, &acts);
                let mut r: Vec<Rect> = p.hits.iter().map(|h| h.1).collect();
                r.extend([p.status, p.text]);
                check(&r, w, h);
            }
        }
    }

    #[test]
    fn settings_never_overlap() {
        let (w, h) = (SETTINGS_W, SETTINGS_H);
        let p = settings_page(w, h, 10);
        let mut r: Vec<Rect> = p.hits.iter().map(|h| h.1).collect();
        r.extend([p.title, p.recent_title]);
        check(&r, w, h);
        let recent = |h: &&(Hit, Rect)| matches!(h.0, Hit::Recent(_));
        assert!(p.hits.iter().filter(recent).count() >= 3);
        let p = pill();
        check(&[p.hits[0].1, p.hits[1].1, p.status], PILL_W, PILL_H);
    }

    #[test]
    fn edges() {
        assert_eq!(edge(2.0, 200.0, 360.0, 420.0), (-1, 0));
        assert_eq!(edge(358.0, 200.0, 360.0, 420.0), (1, 0));
        assert_eq!(edge(350.0, 418.0, 360.0, 420.0), (1, 1));
        assert_eq!(edge(2.0, 10.0, 360.0, 420.0), (-1, -1));
        assert_eq!(edge(180.0, 200.0, 360.0, 420.0), (0, 0));
        assert_eq!(edge(180.0, 419.0, 360.0, 420.0), (0, 1));
    }

    #[test]
    fn actions_fit_the_phase() {
        assert_eq!(
            actions(Phase::Listening, true, true),
            [Action::Finish, Action::Cancel]
        );
        assert_eq!(
            actions(Phase::Error(Problem::ChromeMissing), false, false),
            [Action::GetChrome, Action::Retry]
        );
        assert_eq!(actions(Phase::Held, true, false), [Action::Copy]);
        assert!(actions(Phase::Ready, true, false).is_empty());
        assert_eq!(
            actions(Phase::Ready, false, true),
            [Action::Update, Action::Later]
        );
    }
}
