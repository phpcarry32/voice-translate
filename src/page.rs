//! Everything that depends on how the Google Translate page is built.
//!
//! If Google changes the page, this is the only file to repair. The page is
//! always opened in English (`hl=en`) so the accessible names are predictable,
//! and elements are found by role, label and language, never by class name.

use crate::mode::Mode;
use serde::Deserialize;

pub const ORIGIN: &str = "https://translate.google.com";

pub fn url(mode: Mode) -> String {
    format!(
        "{ORIGIN}/?hl=en&sl={}&tl={}&op=translate",
        mode.source(),
        mode.page_target()
    )
}

/// Reads the state of the page. `LANG` is replaced by the target language.
const SNAPSHOT: &str = r#"(() => {
  const vis = e => {
    const r = e.getBoundingClientRect();
    return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden';
  };
  const all = (q, root = document) => [...root.querySelectorAll(q)].filter(vis);
  const label = e => (e.getAttribute('aria-label') || '').trim();
  const input = all('textarea').find(e => /^source text$/i.test(label(e)));
  // The page holds a second, hidden and disabled button with the same label.
  const mic = all('button').find(e => /^(stop )?translat(e|ion) by voice$/i.test(label(e)));
  const region = [...document.querySelectorAll('[role=region]')].find(e => {
    const by = document.getElementById(e.getAttribute('aria-labelledby') || '');
    return /^translation results?$/i.test(label(e) || (by ? by.textContent.trim() : ''));
  });
  const out = region && all('[lang="LANG"]', region).find(e => !e.closest('button'));
  const text = region ? region.innerText : '';
  const said = input && window.__voiceTranslateClean ? window.__voiceTranslateClean(input.value) : '';
  const about = said ? window.__voiceTranslateRequests.filter(r => r.text.includes(said)) : [];
  const box = mic && mic.getBoundingClientRect();
  return JSON.stringify({
    host: location.hostname,
    path: location.pathname,
    loaded: document.readyState === 'complete',
    online: navigator.onLine,
    captcha: !!document.querySelector('form#captcha-form, iframe[src*="/recaptcha/"][title*="challenge"]')
      || location.pathname.startsWith('/sorry'),
    has_source: !!input,
    source: input ? input.value : '',
    translation: out ? out.innerText : '',
    busy: /^\s*Translating\b/m.test(text),
    failed: /^\s*Translation error\s*$/m.test(text),
    answered: about.length > 0 && about.every(r => r.done),
    pending: !!window.__voiceTranslatePending,
    mic_error: !!window.__voiceTranslateMicError,
    mic: !mic ? 'missing' : mic.disabled ? 'disabled' : /^stop/i.test(label(mic)) ? 'on' : 'off',
    x: box ? box.x + box.width / 2 : 0,
    y: box ? box.y + box.height / 2 : 0,
  });
})()"#;

/// Follows what the page itself does: whether speech recognition is still
/// working on words, and which texts its translation requests were about. A slow
/// answer to half a sentence must not be taken for the whole. The page always listens to the Windows default microphone; when
/// the user chose another one, its audio track is handed to the recognition at
/// the moment the page starts it. `NAME` is replaced by a JSON string or null.
const PREPARE: &str = r#"((name) => {
  if (!window.__voiceTranslateRequests) {
    const requests = window.__voiceTranslateRequests = [];
    const clean = window.__voiceTranslateClean = s => s
      .replace(/\\+u([0-9a-f]{4})/gi, (_, c) => String.fromCharCode(parseInt(c, 16)))
      .toLowerCase().replace(/[^\p{L}\p{M}\p{N}]+/gu, ' ').trim();
    const follow = async (sent, answer) => {
      const request = { text: '', done: false };
      requests.push(request);
      if (requests.length > 60) requests.shift();
      try {
        let text = (await sent).replace(/\+/g, ' ');
        try { text = decodeURIComponent(text); } catch {}
        request.text = clean(text);
        await (await answer).clone().text();
      } catch {}
      request.done = true;
    };
    const original = window.fetch;
    window.fetch = function (resource, options) {
      let sent;
      try {
        // Copied first, because sending uses the body up.
        if (/batchexecute/.test(resource.url || resource)) {
          sent = options && typeof options.body === 'string' ? Promise.resolve(options.body)
            : resource.clone().text();
        }
      } catch {}
      const answer = original.apply(this, arguments);
      if (sent) follow(sent, answer);
      return answer;
    };
  }
  const p = window.webkitSpeechRecognition && webkitSpeechRecognition.prototype;
  if (!p) return 'missing';
  window.__voiceTranslateMic = name;
  window.__voiceTranslateMicError = false;
  window.__voiceTranslatePending = false;
  if (p.__voiceTranslateStart) return 'ok';
  const start = p.__voiceTranslateStart = p.start;
  const followed = new WeakSet();
  let starting = false;
  p.start = function () {
    if (!followed.has(this)) {
      followed.add(this);
      this.addEventListener('result', e => {
        window.__voiceTranslatePending = !e.results[e.results.length - 1].isFinal;
      });
      this.addEventListener('end', () => { window.__voiceTranslatePending = false; });
    }
    const wanted = window.__voiceTranslateMic;
    if (!wanted) return start.call(this);
    // The engine clicks again when nothing seems to happen.
    if (starting) return;
    starting = true;
    const open = async () => {
      const all = await navigator.mediaDevices.enumerateDevices();
      const device = all.find(d => d.kind === 'audioinput' && d.label.startsWith(wanted));
      if (!device) throw new Error('not found');
      const stream = await navigator.mediaDevices.getUserMedia(
        { audio: { deviceId: { exact: device.deviceId } } });
      return stream.getAudioTracks()[0];
    };
    (async () => {
      let track;
      // A Chrome that has just started may not know its microphones yet.
      for (let tries = 1; !track; tries++) {
        try { track = await open(); } catch (e) {
          (window.__vtTries ||= []).push(String(e)); if (tries === 12) throw e;
          await new Promise(r => setTimeout(r, 300));
        }
      }
      this.addEventListener('end', () => track.stop(), { once: true });
      start.call(this, track);
    })().catch(async e => { window.__voiceTranslateMicError = true; window.__vtDebug = String(e) + JSON.stringify((await navigator.mediaDevices.enumerateDevices()).map(d => [d.kind, d.label])); }).finally(() => { starting = false; });
  };
  return 'ok';
})(NAME)"#;

pub fn prepare_script(microphone: Option<&str>) -> String {
    PREPARE.replace("NAME", &serde_json::Value::from(microphone).to_string())
}

pub fn snapshot_script(mode: Mode) -> String {
    SNAPSHOT.replace("LANG", mode.page_target())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mic {
    Missing,
    Disabled,
    Off,
    On,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Snapshot {
    pub host: String,
    pub path: String,
    pub loaded: bool,
    pub online: bool,
    pub captcha: bool,
    pub has_source: bool,
    pub source: String,
    pub translation: String,
    pub busy: bool,
    pub failed: bool,
    /// Google has answered the translation request for all of `source`.
    pub answered: bool,
    /// Chrome is still working out the last words.
    pub pending: bool,
    /// The chosen microphone could not be opened.
    pub mic_error: bool,
    pub mic: Mic,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Voice input can be used.
    Ready,
    Loading,
    /// Consent, sign-in or CAPTCHA: only the user may answer it.
    NeedsUser,
    Offline,
}

impl Snapshot {
    pub fn kind(&self) -> Kind {
        if self.captcha {
            return Kind::NeedsUser;
        }
        if self.host == "translate.google.com" {
            return if self.has_source && matches!(self.mic, Mic::Off | Mic::On) {
                Kind::Ready
            } else {
                Kind::Loading
            };
        }
        // Chrome's own error page.
        if self.host == "chromewebdata" {
            return Kind::Offline;
        }
        if self.host.is_empty() || !self.loaded {
            return Kind::Loading;
        }
        // consent.google.com, accounts.google.com, www.google.com/sorry, or
        // anything else we did not ask for.
        Kind::NeedsUser
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(host: &str) -> Snapshot {
        Snapshot {
            host: host.into(),
            path: "/".into(),
            loaded: true,
            online: true,
            captcha: false,
            has_source: false,
            source: String::new(),
            translation: String::new(),
            busy: false,
            failed: false,
            answered: false,
            pending: false,
            mic_error: false,
            mic: Mic::Missing,
            x: 0.0,
            y: 0.0,
        }
    }

    #[test]
    fn urls() {
        assert_eq!(
            url(Mode::EnBn),
            "https://translate.google.com/?hl=en&sl=en&tl=bn&op=translate"
        );
        assert!(url(Mode::BnBn).contains("sl=bn&tl=en"));
    }

    #[test]
    fn microphone_names_are_quoted() {
        let s = prepare_script(Some("a\"b\\c"));
        assert!(s.ends_with(r#")("a\"b\\c")"#), "{s}");
        assert!(prepare_script(None).ends_with(")(null)"));
    }

    #[test]
    fn classifies_pages() {
        assert_eq!(snap("consent.google.com").kind(), Kind::NeedsUser);
        assert_eq!(snap("accounts.google.com").kind(), Kind::NeedsUser);
        assert_eq!(snap("chromewebdata").kind(), Kind::Offline);
        assert_eq!(snap("").kind(), Kind::Loading);
        let mut s = snap("translate.google.com");
        assert_eq!(s.kind(), Kind::Loading);
        s.has_source = true;
        s.mic = Mic::Disabled;
        assert_eq!(s.kind(), Kind::Loading);
        s.mic = Mic::Off;
        assert_eq!(s.kind(), Kind::Ready);
        s.captcha = true;
        assert_eq!(s.kind(), Kind::NeedsUser);
    }
}
