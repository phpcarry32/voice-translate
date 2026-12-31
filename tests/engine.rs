//! Runs the real engine with the installed Chrome against a stand-in for the
//! Google Translate page. Needs Chrome, Python and OpenSSL:
//!
//! `cargo test --test engine -- --ignored --test-threads 1`
#![cfg(any(windows, target_os = "macos"))]

use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
    sync::mpsc::{channel, Receiver},
    time::{Duration, Instant},
};
use voice_translate::{
    chrome,
    engine::{self, Engine},
    mode::Mode,
    state::{EngineEvent as E, Problem},
};

struct Run {
    engine: Engine,
    events: Receiver<(u64, E)>,
    server: Option<Child>,
    dir: PathBuf,
}

/// Chrome sends all traffic to the mock server of the scenario.
fn start(scenario: &str, serve: bool) -> Run {
    let chrome = chrome::find().expect("Chrome is installed");
    let dir = std::env::temp_dir().join(format!("vt-engine-{}-{scenario}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (server, port) = if serve {
        let mock = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mock/server.py");
        let child = Command::new(if cfg!(windows) { "python" } else { "python3" })
            .arg(mock)
            .arg(scenario)
            .arg(&dir)
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let port = loop {
            if let Ok(p) = fs::read_to_string(dir.join("port")) {
                break p;
            }
            assert!(Instant::now() < end, "the mock server did not start");
            std::thread::sleep(Duration::from_millis(50));
        };
        (Some(child), port)
    } else {
        (None, "9".to_owned())
    };
    let extra = vec![
        "--ignore-certificate-errors".to_owned(),
        format!("--host-resolver-rules=MAP * 127.0.0.1:{port}"),
    ];

    let (tx, events) = channel();
    let engine = Engine::spawn_with(Some(chrome), extra, dir.join("profile"), move |s, e| {
        let _ = tx.send((s, e));
    });
    Run {
        engine,
        events,
        server,
        dir,
    }
}

impl Run {
    fn go(&self, session: u64) {
        self.engine.send(engine::Command::Start {
            session,
            mode: Mode::EnBn,
            microphone: None,
        });
    }

    fn next(&self) -> E {
        self.events
            .recv_timeout(Duration::from_secs(40))
            .expect("the engine reports something")
            .1
    }

    /// Next event that is not just live text.
    fn step(&self) -> E {
        loop {
            match self.next() {
                E::Live { .. } => {}
                e => return e,
            }
        }
    }

    fn listen(&self) {
        assert_eq!(self.step(), E::Starting);
        assert_eq!(self.step(), E::Listening);
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.engine.quit();
        if let Some(s) = &mut self.server {
            let _ = s.kill();
            let _ = s.wait();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
#[ignore = "needs Chrome"]
fn waits_for_the_last_words_and_their_translation() {
    let r = start("speech", true);
    for session in 1..=2 {
        r.go(session);
        r.listen();
        assert!(matches!(r.next(), E::Live { .. }));
        std::thread::sleep(Duration::from_millis(900));
        r.engine.send(engine::Command::Stop);
        assert_eq!(r.step(), E::Translating);
        let done = E::Final {
            source: "good morning tea".into(),
            text: "শুভ সকাল চা".into(),
        };
        assert_eq!(r.step(), done);
    }
}

#[test]
#[ignore = "needs Chrome"]
fn the_last_words_are_waited_for() {
    let r = start("behind", true);
    r.go(1);
    r.listen();
    assert!(matches!(r.next(), E::Live { .. }));
    std::thread::sleep(Duration::from_millis(700));
    r.engine.send(engine::Command::Stop);
    assert_eq!(r.step(), E::Translating);
    assert!(matches!(r.step(), E::Final { text, .. } if text == "শুভ সকাল চা"));
}

#[test]
#[ignore = "needs Chrome"]
fn a_late_answer_to_half_the_sentence_is_not_typed() {
    let r = start("lateanswer", true);
    r.go(1);
    r.listen();
    std::thread::sleep(Duration::from_millis(1100));
    r.engine.send(engine::Command::Stop);
    assert_eq!(r.step(), E::Translating);
    assert!(matches!(r.step(), E::Final { text, .. } if text == "শুভ সকাল চা"));
}

#[test]
#[ignore = "needs Chrome"]
fn finishes_when_google_stops_listening() {
    let r = start("selfstop", true);
    r.go(1);
    r.listen();
    assert_eq!(r.step(), E::Translating);
    assert!(matches!(r.step(), E::Final { text, .. } if text == "শুভ সকাল"));
}

#[test]
#[ignore = "needs Chrome"]
fn consent_is_left_to_the_user() {
    let r = start("consent", true);
    r.go(1);
    assert_eq!(r.step(), E::Starting);
    assert_eq!(r.step(), E::Attention);
    r.listen();
}

#[test]
#[ignore = "needs Chrome"]
fn silence_is_reported() {
    let r = start("silence", true);
    r.go(1);
    r.listen();
    r.engine.send(engine::Command::Stop);
    assert_eq!(r.step(), E::Translating);
    assert_eq!(r.step(), E::Failed(Problem::NoSpeech));
}

#[test]
#[ignore = "needs Chrome"]
fn dead_microphone_button_is_reported() {
    let r = start("blocked", true);
    r.go(1);
    assert_eq!(r.step(), E::Starting);
    assert_eq!(r.step(), E::Failed(Problem::MicBlockedInChrome));
}

#[test]
#[ignore = "needs Chrome"]
fn closed_window_is_reported_and_reopened() {
    let r = start("closed", true);
    for session in 1..=2 {
        r.go(session);
        r.listen();
        // Matches only the Chrome that uses this test's own profile folder.
        let profile = r.dir.file_name().unwrap().to_string_lossy();
        if cfg!(target_os = "macos") {
            let args = ["-9", "-f", &format!("user-data-dir=.*{profile}")];
            Command::new("pkill").args(args).status().unwrap();
            assert_eq!(r.step(), E::Failed(Problem::ChromeClosed));
            continue;
        }
        let script = format!(
            "Get-CimInstance Win32_Process -Filter \"Name='chrome.exe'\" | \
             Where-Object {{ $_.CommandLine -like '*{}*' }} | \
             ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
            profile
        );
        let args = ["-NoProfile", "-Command", &script];
        Command::new("powershell").args(args).status().unwrap();
        assert_eq!(r.step(), E::Failed(Problem::ChromeClosed));
    }
}

#[test]
#[ignore = "needs Chrome"]
fn cancel_ends_quietly() {
    let r = start("cancel", true);
    r.go(1);
    r.listen();
    r.engine.send(engine::Command::Cancel);
    r.go(2);
    r.listen();
}

#[test]
#[ignore = "needs Chrome"]
fn offline_is_reported() {
    let r = start("offline", false);
    r.go(1);
    assert_eq!(r.step(), E::Starting);
    assert_eq!(r.step(), E::Failed(Problem::Offline));
}

#[test]
fn missing_chrome_is_reported() {
    let (tx, events) = channel();
    let mut engine = Engine::spawn_with(None, vec![], std::env::temp_dir(), move |_, e| {
        let _ = tx.send(e);
    });
    engine.send(engine::Command::Start {
        session: 1,
        mode: Mode::BnBn,
        microphone: None,
    });
    assert_eq!(events.recv(), Ok(E::Starting));
    assert_eq!(events.recv(), Ok(E::Failed(Problem::ChromeMissing)));
    engine.quit();
}
