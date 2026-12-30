//! Minimal Chrome DevTools Protocol client over `--remote-debugging-pipe`:
//! JSON messages that end with a zero byte. No network port is involved.

use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    sync::mpsc::{channel, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CdpError {
    /// Chrome has gone.
    Closed,
    Timeout,
    /// Chrome refused the command, or a script threw.
    Refused(String),
}

pub struct Client {
    out: Box<dyn Write + Send>,
    incoming: Receiver<Value>,
    next_id: u64,
    pub session: Option<String>,
}

impl Client {
    pub fn new(out: Box<dyn Write + Send>, input: Box<dyn Read + Send>) -> Self {
        let (tx, incoming) = channel();
        thread::spawn(move || {
            let mut input = BufReader::new(input);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match input.read_until(0, &mut buf) {
                    Ok(n) if n > 0 && buf.last() == Some(&0) => {}
                    _ => break,
                }
                buf.pop();
                let Ok(msg) = serde_json::from_slice(&buf) else {
                    continue;
                };
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });
        Self {
            out,
            incoming,
            next_id: 0,
            session: None,
        }
    }

    /// Sends a command to the attached page, or to the browser when none is.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, CdpError> {
        let session = self.session.clone();
        self.call_in(session.as_deref(), method, params, Duration::from_secs(10))
    }

    pub fn call_browser(&mut self, method: &str, params: Value) -> Result<Value, CdpError> {
        self.call_in(None, method, params, Duration::from_secs(10))
    }

    pub fn call_in(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CdpError> {
        self.next_id += 1;
        let id = self.next_id;
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = s.into();
        }
        let mut bytes = msg.to_string().into_bytes();
        bytes.push(0);
        self.out
            .write_all(&bytes)
            .and_then(|()| self.out.flush())
            .map_err(|_| CdpError::Closed)?;

        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let mut msg = match self.incoming.recv_timeout(left) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => return Err(CdpError::Timeout),
                Err(RecvTimeoutError::Disconnected) => return Err(CdpError::Closed),
            };
            if msg["id"].as_u64() == Some(id) {
                if let Some(e) = msg.get("error") {
                    let text = e["message"].as_str().unwrap_or("unknown").to_owned();
                    return Err(CdpError::Refused(text));
                }
                return Ok(msg["result"].take());
            }
            // The user closed the page, or it crashed.
            let method = msg["method"].as_str().unwrap_or_default();
            if session.is_some()
                && (method == "Inspector.targetCrashed"
                    || (method == "Target.detachedFromTarget"
                        && msg["params"]["sessionId"].as_str() == session))
            {
                self.session = None;
                return Err(CdpError::Closed);
            }
        }
    }

    /// Runs a script that returns a string.
    pub fn eval(&mut self, script: &str) -> Result<String, CdpError> {
        let r = self.call(
            "Runtime.evaluate",
            json!({ "expression": script, "returnByValue": true }),
        )?;
        r["result"]["value"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| {
                let e = &r["exceptionDetails"]["exception"]["description"];
                CdpError::Refused(e.as_str().unwrap_or("no value").to_owned())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn client(replies: &[&str]) -> Client {
        let mut bytes = Vec::new();
        for r in replies {
            bytes.extend_from_slice(r.as_bytes());
            bytes.push(0);
        }
        Client::new(Box::new(std::io::sink()), Box::new(Cursor::new(bytes)))
    }

    #[test]
    fn skips_events_and_matches_ids() {
        let mut c = client(&[
            r#"{"method":"Page.loadEventFired"}"#,
            r#"{"id":1,"result":{"ok":true}}"#,
            r#"{"id":2,"error":{"message":"nope"}}"#,
        ]);
        assert_eq!(c.call("A", json!({})).unwrap()["ok"], true);
        assert_eq!(
            c.call("B", json!({})),
            Err(CdpError::Refused("nope".into()))
        );
        assert_eq!(c.call("C", json!({})), Err(CdpError::Closed));
    }

    #[test]
    fn notices_a_closed_page() {
        let mut c =
            client(&[r#"{"method":"Target.detachedFromTarget","params":{"sessionId":"S"}}"#]);
        c.session = Some("S".into());
        assert_eq!(c.call("A", json!({})), Err(CdpError::Closed));
        assert_eq!(c.session, None);
    }
}
